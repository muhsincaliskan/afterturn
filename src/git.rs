use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Snapshot {
    pub branch: Option<String>,
    pub commit: String,
    pub dirty: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefState {
    SameRef,
    MovedRef,
    Unknown,
}

pub fn compare(recorded: Option<&Snapshot>, current: Option<&Snapshot>) -> RefState {
    match (recorded, current) {
        (Some(a), Some(b)) if a.commit == b.commit && a.branch == b.branch => RefState::SameRef,
        (Some(_), Some(_)) => RefState::MovedRef,
        _ => RefState::Unknown,
    }
}

fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    let output = cmd
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

pub fn snapshot(root: &Path) -> Option<Snapshot> {
    let top = String::from_utf8(git(root, &["rev-parse", "--show-toplevel"])?).ok()?;
    if Path::new(top.trim_end()).canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let commit = String::from_utf8(git(root, &["rev-parse", "--verify", "HEAD"])?).ok()?;
    let branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|value| value.trim_end().to_owned());
    let dirty = !git(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
    )?
    .is_empty();
    Some(Snapshot {
        branch,
        commit: commit.trim_end().to_owned(),
        dirty,
    })
}

/// The repository behind a folder. Every linked worktree shares it.
pub fn repository(dir: &Path) -> Option<PathBuf> {
    let common = String::from_utf8(git(dir, &["rev-parse", "--git-common-dir"])?).ok()?;
    dir.join(common.trim_end()).canonicalize().ok()
}

pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    let top = String::from_utf8(git(dir, &["rev-parse", "--show-toplevel"])?).ok()?;
    Path::new(top.trim_end()).canonicalize().ok()
}

/// A hash that changes with the commit, a tracked file's content or the set of
/// untracked files. Later edits to a file that stays untracked are not seen.
pub fn fingerprint(root: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    for args in [
        &["rev-parse", "--verify", "HEAD"][..],
        &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
        &["diff", "--no-ext-diff", "--no-textconv", "HEAD"],
    ] {
        let output = git(root, args)?;
        hash.update(output.len().to_le_bytes());
        hash.update(output);
    }
    Some(format!("{:x}", hash.finalize()))
}

/// Subjects of the commits after `from`, newest first. None if `from` is not
/// an ancestor of the current commit, for example on another branch.
pub fn commits_since(root: &Path, from: &str) -> Option<Vec<String>> {
    // The value comes from a synced file, so never let it be read as an option.
    if from.is_empty() || !from.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    git(root, &["merge-base", "--is-ancestor", from, "HEAD"])?;
    let range = format!("{from}..HEAD");
    let log = git(
        root,
        &["log", "--no-show-signature", "--format=%h %s", &range],
    )?;
    Some(
        String::from_utf8_lossy(&log)
            .lines()
            .map(str::to_owned)
            .collect(),
    )
}

/// Paths from `git ... -z` output.
fn paths(output: &[u8]) -> impl Iterator<Item = String> {
    output
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            // `git log` puts a line break before the first path of a commit.
            String::from_utf8_lossy(path)
                .trim_start_matches('\n')
                .to_owned()
        })
}

/// Files that differ from `from`, or from the last commit without it, and
/// untracked ones. A renamed file counts under both names.
fn changed(root: &Path, from: Option<&str>) -> Option<Vec<String>> {
    let base = from.unwrap_or("HEAD");
    let tracked = git(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            base,
            "--",
        ],
    )?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    Some(paths(&tracked).chain(paths(&untracked)).collect())
}

/// Files changed since a handoff's commit, including uncommitted ones. Only
/// the uncommitted ones when that commit is not part of the current branch.
pub fn changed_since(root: &Path, from: Option<&str>) -> Option<Vec<String>> {
    let from = from.filter(|from| commits_since(root, from).is_some());
    changed(root, from)
}

/// What is being worked on: uncommitted files and what the current branch
/// changed. On the default branch, the last few commits stand in for that.
pub fn working_files(root: &Path) -> Option<Vec<String>> {
    const RECENT_COMMITS: &str = "-5";
    let revision = |args: &[&str]| -> Option<String> {
        let text = String::from_utf8(git(root, args)?).ok()?;
        Some(text.trim_end().to_owned())
    };
    let head = revision(&["rev-parse", "--verify", "HEAD"])?;
    let base = [
        "refs/remotes/origin/HEAD",
        "refs/heads/main",
        "refs/heads/master",
    ]
    .into_iter()
    .find_map(|default| revision(&["merge-base", "HEAD", default]))
    .filter(|base| *base != head);
    let mut files = changed(root, base.as_deref())?;
    if base.is_none() {
        let recent = git(
            root,
            &[
                "log",
                RECENT_COMMITS,
                "--no-show-signature",
                "--no-renames",
                "--format=",
                "--name-only",
                "-z",
            ],
        )?;
        files.extend(paths(&recent));
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|file| seen.insert(file.clone()));
    Some(files)
}

/// Commits that touched a file, newest first, each with its time. The path is
/// relative to `folder`. None outside a repository or before its first commit.
pub fn file_commits(folder: &Path, path: &str, limit: usize) -> Option<Vec<(String, String)>> {
    let log = git(
        folder,
        &[
            "--literal-pathspecs",
            "log",
            "--no-show-signature",
            "--format=%H %cI",
            &format!("--max-count={limit}"),
            "--",
            path,
        ],
    )?;
    Some(
        String::from_utf8_lossy(&log)
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(commit, at)| (commit.to_owned(), at.to_owned()))
            .collect(),
    )
}

pub fn file_at(folder: &Path, commit: &str, path: &str) -> Option<Vec<u8>> {
    git(folder, &["cat-file", "blob", &format!("{commit}:./{path}")])
}

pub async fn observe(root: Option<&std::path::PathBuf>) -> Option<Snapshot> {
    let root = root?.clone();
    tokio::task::spawn_blocking(move || snapshot(&root))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_does_not_mistake_dirty_for_ref_change() {
        let a = Snapshot {
            branch: Some("main".into()),
            commit: "abc".into(),
            dirty: false,
        };
        let b = Snapshot {
            dirty: true,
            ..a.clone()
        };
        assert_eq!(compare(Some(&a), Some(&b)), RefState::SameRef);
        assert_eq!(compare(Some(&a), None), RefState::Unknown);
        assert_eq!(
            compare(Some(&a), Some(&Snapshot { branch: None, ..b })),
            RefState::MovedRef
        );
    }
}
