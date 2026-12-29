//! What the dashboard's setup guide and the macOS app need: the state of this
//! home, and connecting it to its remote repository.

use crate::{
    app,
    home::{Home, git},
    sync::{self, SharedStatus},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{path::Path, process::Command};

#[derive(Debug, Serialize)]
pub struct Setup {
    pub version: &'static str,
    /// How to start Afterturn in a terminal on this computer.
    pub command: String,
    /// True when this service was started by the macOS app.
    pub app: bool,
    pub home: Option<String>,
    pub remote: Option<String>,
    /// Git knows whose name to put on a commit.
    pub identity: bool,
}

pub fn state(root: Option<&Path>) -> Setup {
    let app = app::bundled_executable();
    Setup {
        version: env!("CARGO_PKG_VERSION"),
        command: app.as_ref().map_or_else(
            || "afterturn".into(),
            |exe| shell_word(&exe.to_string_lossy()),
        ),
        app: app.is_some(),
        home: root.map(|root| root.display().to_string()),
        remote: root.and_then(remote).map(|url| without_credentials(&url)),
        identity: root.is_some_and(has_identity),
    }
}

fn shell_word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@%:=,".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

fn remote(root: &Path) -> Option<String> {
    let names = git(root, &["remote"]).ok()?;
    let url = git(root, &["remote", "get-url", names.lines().next()?]).ok()?;
    Some(url.trim().to_owned())
}

/// Git can also guess a name from the computer's, which it then refuses to use
/// or puts on every commit, so only what was set counts.
fn has_identity(root: &Path) -> bool {
    ["user.name", "user.email"].iter().all(|key| {
        let variable = key.replace("user.", "GIT_AUTHOR_").to_uppercase();
        std::env::var(variable).is_ok_and(|value| !value.is_empty())
            || git(root, &["config", key]).is_ok_and(|value| !value.trim().is_empty())
    })
}

fn without_credentials(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if parsed.password().is_some() || parsed.scheme().starts_with("http") => {
            let _ = parsed.set_password(None);
            let _ = parsed.set_username("");
            parsed.to_string()
        }
        _ => url.to_owned(),
    }
}

/// Accept the address forms people copy from a Git host, or a folder. Git reads
/// other forms as options or as commands to run.
pub fn repository_address(text: &str) -> Result<String> {
    let text = text.trim();
    let bad = text.is_empty() || text.starts_with('-') || text.chars().any(|c| c.is_control());
    let https = url::Url::parse(text)
        .ok()
        .filter(|url| url.scheme() == "https");
    if let Some(url) = &https {
        ensure!(
            url.password().is_none(),
            "Leave the password or token out of the address. Git asks for it, or keeps it in your keychain."
        );
    }
    let ssh = text.starts_with("ssh://")
        || text.split_once(':').is_some_and(|(host, path)| {
            host.contains('@') && !host.contains('/') && !path.is_empty() && !path.starts_with(':')
        });
    ensure!(
        !bad && (https.is_some() || ssh || Path::new(text).is_absolute()),
        "Paste the repository's address, such as https://github.com/you/afterturn-home.git or git@github.com:you/afterturn-home.git."
    );
    Ok(text.to_owned())
}

/// Run Git against a remote without a terminal to ask for a password in.
pub fn remote_git(args: &[&str], url: &str) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .context("Git is not installed or not on PATH")?;
    if !output.status.success() {
        bail!(
            "Git could not open this repository. Check the address, and that this computer may use it: run git ls-remote {} in a terminal, sign in there if it asks, then try again.\n{}",
            shell_word(url),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Give a home that has no remote yet an empty repository, and sync to it.
pub fn connect(root: &Path, address: &str, status: &SharedStatus) -> Result<()> {
    let url = repository_address(address)?;
    ensure!(
        remote(root).is_none(),
        "This home already has a repository. Change it with git remote set-url in {}.",
        root.display()
    );
    ensure!(
        has_identity(root),
        "Git does not know your name yet. Set user.name and user.email first."
    );
    let refs = remote_git(&["ls-remote", "--", &url], &url)?;
    ensure!(
        refs.trim().is_empty(),
        "This repository is not empty, so nothing was connected. Choose an empty one here. If it holds your home from another computer, follow \"On another computer\" below instead."
    );
    git(root, &["remote", "add", "origin", &url])?;
    if let Err(error) = sync::sync_and_note(root, status) {
        // Only a first sync that reached the repository makes it this home's.
        if git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_err() {
            git(root, &["remote", "remove", "origin"])?;
        }
        return Err(error);
    }
    Ok(())
}

/// Clone a home from its repository. An empty repository becomes a new home.
pub fn clone(address: &str, target: &Path) -> Result<Home> {
    let url = repository_address(address)?;
    ensure!(
        !target.exists(),
        "{} already exists. Nothing was changed.",
        target.display()
    );
    let parent = target.parent().context("The home needs a parent folder")?;
    // Cloned aside, so a repository that is not a home leaves nothing behind.
    let aside = tempfile::Builder::new()
        .prefix(".afterturn-clone-")
        .tempdir_in(parent)?;
    let clone = aside.path().join("home");
    let path = clone.to_string_lossy();
    remote_git(&["clone", "-q", "--", &url, &path], &url)?;
    if git(&clone, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        Home::init(&clone)?;
    } else {
        Home::open(&clone).context("This repository does not hold an Afterturn home")?;
    }
    std::fs::rename(&clone, target)?;
    Home::open(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_plain_repository_addresses() {
        for good in [
            "https://github.com/me/home.git",
            " git@github.com:me/home.git ",
            "ssh://git@example.test/me/home",
        ] {
            assert!(repository_address(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "home",
            "--upload-pack=touch x",
            "ext::sh -c id",
            "me@x::sh -c id",
            "http://example.test/home",
            "https://me:token@github.com/me/home.git",
        ] {
            assert!(repository_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hides_credentials_and_quotes_paths() {
        assert_eq!(
            without_credentials("https://me:token@github.com/me/home.git"),
            "https://github.com/me/home.git"
        );
        assert_eq!(
            without_credentials("git@github.com:me/home.git"),
            "git@github.com:me/home.git"
        );
        assert_eq!(shell_word("/Applications/A.app/x"), "/Applications/A.app/x");
        assert_eq!(shell_word("/My Apps/it's"), r"'/My Apps/it'\''s'");
    }
}
