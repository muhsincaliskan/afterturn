//! Keep the home repository in step with its remote through Git.

use crate::{
    cloud,
    home::{Home, git, refresh_git_files},
    link, secrets,
};
use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

/// The background sync's last outcome, for the dashboard.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// False when the service runs without a synced home.
    pub enabled: bool,
    /// False while the home is only on this computer.
    pub remote: bool,
    pub synced_at: Option<DateTime<Utc>>,
    /// Why the last attempt failed. Cleared by the next success.
    pub error: Option<String>,
}

pub type SharedStatus = Arc<Mutex<Status>>;

/// The timer and the dashboard's button must not run Git in the home at once.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Sync, and remember how it went.
pub fn sync_and_note(root: &Path, status: &SharedStatus) -> Result<Report> {
    let _turn = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let result = sync_all(root, None, false);
    let mut status = status.lock().unwrap_or_else(|poison| poison.into_inner());
    status.enabled = true;
    match &result {
        Ok(report) => {
            status.remote = report.remote;
            status.synced_at = Some(Utc::now());
            status.error = None;
        }
        Err(error) => status.error = Some(format!("{error:#}")),
    }
    result
}

/// Sync the home, then exchange the chosen part of it with the cloud memory.
pub fn sync_all(root: &Path, message: Option<&str>, allow_secrets: bool) -> Result<Report> {
    let mut report = sync(root, message, allow_secrets)?;
    // The sync itself worked, so a skill that cannot be linked is only reported.
    match Home::open(root).and_then(|home| link::refresh_skills(&home)) {
        Ok(steps) => {
            let changed = |step: &link::Step| !matches!(step.outcome, link::Outcome::Skipped(_));
            for step in steps.into_iter().filter(changed) {
                tracing::info!(agent = step.agent, outcome = ?step.outcome, "{}", step.target.display());
            }
        }
        Err(error) => tracing::warn!("cannot update linked skills: {error:#}"),
    }
    let Some(cloud) = cloud::exchange(root, allow_secrets)? else {
        return Ok(report);
    };
    for refused in &cloud.refused {
        tracing::warn!("not taken from the cloud memory: {refused}");
    }
    if !cloud.taken.is_empty() {
        let after = sync(
            root,
            Some("Take records from the cloud memory"),
            allow_secrets,
        )?;
        report.committed |= after.committed;
        report.pulled |= after.pulled;
        report.pushed |= after.pushed;
    }
    if !cloud.conflicts.is_empty() {
        bail!(
            "These records changed both here and in the cloud. Both versions are kept and everything else was synced. Choose with afterturn cloud resolve <path> --keep home (or cloud), then sync again:\n{}",
            listed(&cloud.conflicts)
        );
    }
    report.cloud = Some((cloud.published, cloud.taken.len()));
    Ok(report)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub committed: bool,
    pub pulled: bool,
    pub pushed: bool,
    pub remote: bool,
    /// Files published to the cloud memory and records taken from it.
    pub cloud: Option<(usize, usize)>,
}

/// Commit local changes, rebase onto the remote and push. A conflict stops the
/// sync, restores the local state and lists the files; nothing is merged for you.
/// A change that looks like a credential also stops it, before anything is
/// committed, unless `allow_secrets` is set.
pub fn sync(root: &Path, message: Option<&str>, allow_secrets: bool) -> Result<Report> {
    let mut report = Report::default();
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        bail!("{} is not a Git repository", root.display());
    }
    refresh_git_files(root)?;
    if git(root, &["status", "--porcelain"])?.trim().is_empty() {
        report.committed = false;
    } else {
        git(root, &["add", "-A"])?;
        if !allow_secrets {
            let found = staged_secrets(root)?;
            if !found.is_empty() {
                git(root, &["reset", "-q"])?;
                bail!(
                    "These changes look like they hold a password or token. Nothing was committed or pushed. Remove them, or run afterturn sync --allow-secrets if they are harmless:\n{}",
                    listed(&found)
                );
            }
        }
        let message = message.map(str::to_owned).unwrap_or_else(|| {
            format!(
                "Sync from {} at {}",
                machine_name(),
                chrono::Local::now().format("%Y-%m-%d %H:%M")
            )
        });
        git(root, &["commit", "-q", "-m", &message])?;
        report.committed = true;
    }
    report.remote = !git(root, &["remote"])?.trim().is_empty();
    if !report.remote {
        return Ok(report);
    }
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_owned();
    let upstream = git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_ok();
    let remote_branch = if upstream {
        git(root, &["fetch", "-q"])?;
        Some("@{upstream}".to_owned())
    } else {
        let remote = git(root, &["remote"])?
            .lines()
            .next()
            .unwrap_or("origin")
            .to_owned();
        git(root, &["fetch", "-q", &remote])?;
        let candidate = format!("{remote}/{branch}");
        git(root, &["rev-parse", "--verify", "-q", &candidate])
            .ok()
            .map(|_| candidate)
    };
    if let Some(remote_branch) = &remote_branch {
        let behind = git(
            root,
            &["rev-list", "--count", &format!("HEAD..{remote_branch}")],
        )?;
        if behind.trim() != "0" {
            if let Err(error) = git(root, &["rebase", "-q", remote_branch]) {
                let conflicts =
                    git(root, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
                let _ = git(root, &["rebase", "--abort"]);
                if conflicts.trim().is_empty() {
                    return Err(error);
                }
                bail!(
                    "The same files changed here and on another machine. Your local commit is kept; nothing was pushed. Resolve these files with git in {} and run afterturn sync again:\n{}",
                    root.display(),
                    conflicts.trim()
                );
            }
            report.pulled = true;
        }
        let ahead = git(
            root,
            &["rev-list", "--count", &format!("{remote_branch}..HEAD")],
        )?;
        if ahead.trim() != "0" {
            git(root, &["push", "-q"])?;
            report.pushed = true;
        }
    } else {
        git(root, &["push", "-q", "-u", "origin", &branch])?;
        report.pushed = true;
    }
    Ok(report)
}

const MAX_LISTED: usize = 10;

/// One place per line, shortened when there are many.
pub fn listed(found: &[String]) -> String {
    let mut lines: Vec<_> = found.iter().take(MAX_LISTED).cloned().collect();
    if found.len() > MAX_LISTED {
        lines.push(format!("and {} more", found.len() - MAX_LISTED));
    }
    lines.join("\n")
}

/// `file:line (kind)` for each likely secret in the lines about to be committed.
pub fn staged_secrets(root: &Path) -> Result<Vec<String>> {
    let diff = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "--unified=0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ],
    )?;
    let mut found = Vec::new();
    let mut file = "";
    let mut lines = diff.lines();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_prefix("+++ b/") {
            file = name.trim_end_matches('\t');
        }
        let Some((removed, start, added)) = line.strip_prefix("@@ ").and_then(hunk) else {
            continue;
        };
        // Counted, so that content such as "++ b/x" is not read as a header.
        let mut text = String::new();
        let (mut removed, mut added) = (removed, added);
        while removed + added > 0 {
            let Some(line) = lines.next() else { break };
            if let Some(line) = line.strip_prefix('+') {
                text.push_str(line);
                text.push('\n');
                added = added.saturating_sub(1);
            } else if line.starts_with('-') {
                removed = removed.saturating_sub(1);
            }
        }
        for (line, kind) in secrets::lines(&text) {
            found.push(format!("{file}:{} ({kind})", start + line - 1));
        }
    }
    Ok(found)
}

/// Removed count, first added line and added count from `-a,b +c,d @@`.
fn hunk(header: &str) -> Option<(usize, usize, usize)> {
    let mut parts = header.split(' ');
    let mut range = |sign| {
        let range = parts.next()?.strip_prefix(sign)?;
        let (start, count) = range.split_once(',').unwrap_or((range, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    let (_, removed): (usize, usize) = range('-')?;
    let (start, added) = range('+')?;
    Some((removed, start, added))
}

fn machine_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| "this machine".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run(dir: &Path, args: &[&str]) -> Result<String> {
        git(dir, args)
    }

    fn clone(remote: &Path, to: &Path) -> Result<()> {
        let status = std::process::Command::new("git")
            .args(["clone", "-q"])
            .arg(remote)
            .arg(to)
            .status()?;
        assert!(status.success());
        run(to, &["config", "user.name", "Test"])?;
        run(to, &["config", "user.email", "test@example.test"])?;
        Ok(())
    }

    #[test]
    fn changes_travel_between_two_machines_and_conflicts_are_reported() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let remote = dir.path().join("remote.git");
        let status = std::process::Command::new("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&remote)
            .status()?;
        assert!(status.success());
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        clone(&remote, &a)?;
        fs::write(a.join("note.md"), "first\n")?;
        let first = sync(&a, None, false)?;
        assert!(first.committed && first.pushed);

        // The default of Git for Windows, set here so that every system tests it.
        let status = std::process::Command::new("git")
            .args(["clone", "-q", "-c", "core.autocrlf=true"])
            .arg(&remote)
            .arg(&b)
            .status()?;
        assert!(status.success());
        run(&b, &["config", "user.name", "Test"])?;
        run(&b, &["config", "user.email", "test@example.test"])?;
        assert_eq!(fs::read_to_string(b.join("note.md"))?, "first\n");
        fs::write(b.join("other.md"), "from b\n")?;
        sync(&b, None, false)?;
        fs::write(a.join("third.md"), "from a\n")?;
        let report = sync(&a, None, false)?;
        assert!(report.pulled && report.pushed);
        assert_eq!(fs::read_to_string(a.join("other.md"))?, "from b\n");
        assert_eq!(
            sync(&a, None, false)?,
            Report {
                remote: true,
                ..Report::default()
            }
        );

        sync(&b, None, false)?;
        fs::write(a.join("note.md"), "edited on a\n")?;
        fs::write(b.join("note.md"), "edited on b\n")?;
        sync(&a, None, false)?;
        let status = SharedStatus::default();
        let error = sync_and_note(&b, &status).unwrap_err().to_string();
        let noted = status.lock().unwrap().clone();
        assert!(noted.enabled && noted.synced_at.is_none());
        assert!(noted.error.unwrap().contains("note.md"));
        assert!(error.contains("note.md"), "{error}");
        assert_eq!(fs::read_to_string(b.join("note.md"))?, "edited on b\n");
        Ok(())
    }

    #[test]
    fn a_likely_secret_is_not_committed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        run(root, &["init", "-q", "-b", "main"])?;
        run(root, &["config", "user.name", "Test"])?;
        run(root, &["config", "user.email", "test@example.test"])?;
        fs::write(root.join("döküm notu.md"), "one\ntwo\n")?;
        sync(root, None, false)?;

        let leak = format!("one\n++ b/x\npassword: {}\ntwo\n", "hunter2-hunter2");
        fs::write(root.join("döküm notu.md"), &leak)?;
        let error = sync(root, None, false).unwrap_err().to_string();
        assert!(error.contains("döküm notu.md:3 (password"), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
        assert_eq!(run(root, &["rev-list", "--count", "HEAD"])?.trim(), "1");
        assert!(run(root, &["diff", "--cached", "--name-only"])?.is_empty());

        // Accepted once, the unchanged line does not stop later syncs.
        sync(root, None, true)?;
        fs::write(root.join("döküm notu.md"), leak + "three\n")?;
        assert!(sync(root, None, false)?.committed);
        Ok(())
    }

    #[test]
    fn works_without_a_remote() -> Result<()> {
        let dir = tempfile::tempdir()?;
        run(dir.path(), &["init", "-q", "-b", "main"])?;
        run(dir.path(), &["config", "user.name", "Test"])?;
        run(dir.path(), &["config", "user.email", "test@example.test"])?;
        fs::write(dir.path().join("a.md"), "a\n")?;
        let report = sync(dir.path(), None, false)?;
        assert!(report.committed && !report.remote);
        Ok(())
    }
}
