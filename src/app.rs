//! Afterturn.app on macOS. Opening it sets up a home the first time, starts the
//! background service and shows the dashboard. The app has no window of its own.

use crate::{home, service, setup};
use anyhow::{Context, Result, bail};
use std::{
    io::IsTerminal,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

const HOME_FOLDER: &str = "afterturn-home";
/// The service syncs before it listens, so a slow network delays it.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// Finder starts apps with a PATH that lacks Homebrew's Git and gh.
const EXTRA_PATH: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

const NEW: &str = "Start new";
const EXISTING: &str = "Use my repository";
const QUIT: &str = "Quit";

/// This executable, when it is the one inside an .app bundle.
pub fn bundled_executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut folders = exe.ancestors().skip(1);
    let inside = folders.next()?.ends_with("Contents/MacOS")
        && folders
            .nth(1)?
            .extension()
            .is_some_and(|kind| kind == "app");
    inside.then_some(exe)
}

/// Opened from Finder, not run as a command.
pub fn opened() -> bool {
    std::env::args_os().len() == 1
        && !std::io::stdin().is_terminal()
        && bundled_executable().is_some()
}

/// Run before any thread is started.
pub fn run() -> Result<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: called first in main, while the process has a single thread.
    unsafe { std::env::set_var("PATH", with_extra_path(&path)) };
    let opened = open();
    if let Err(error) = &opened {
        dialog(&format!("{error:#}"), &["OK"])?;
    }
    opened
}

fn with_extra_path(path: &str) -> String {
    let mut parts: Vec<_> = path.split(':').filter(|part| !part.is_empty()).collect();
    for extra in EXTRA_PATH {
        if !parts.contains(&extra) {
            parts.push(extra);
        }
    }
    parts.join(":")
}

fn open() -> Result<()> {
    let exe = bundled_executable().context("Not inside an app")?;
    if temporary(&exe) {
        bail!("Drag Afterturn to the Applications folder first, then open it from there.");
    }
    let git = Command::new("git").arg("--version").output();
    if !git.is_ok_and(|output| output.status.success()) {
        bail!(
            "Afterturn keeps your memory in Git, which is not installed yet. If macOS offers to install the command line developer tools, accept. Then open Afterturn again."
        );
    }
    let (home, new) = match home::MachineConfig::load()?.home {
        Some(path) => (home::Home::open(&path)?, false),
        None => match first_home()? {
            Some(home) => (home, true),
            None => return Ok(()),
        },
    };
    let port = home.manifest.serve.port;
    // Always restarted: this picks up new projects and a new version of the app.
    service::apply(&service::install_plan()?, true)?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let started = Instant::now();
    while TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_err() {
        if started.elapsed() > START_TIMEOUT {
            bail!(
                "Afterturn did not start. The reason is at the end of ~/Library/Logs/afterturn.log."
            );
        }
        sleep(Duration::from_millis(200));
    }
    let page = if new { "setup" } else { "" };
    let status = Command::new("open")
        .arg(format!("http://127.0.0.1:{port}/{page}"))
        .status()?;
    if !status.success() {
        bail!("Afterturn is running. Open http://127.0.0.1:{port} in your browser.");
    }
    Ok(())
}

/// On the disk image, or in the read-only copy macOS makes of an app that was
/// not moved after the download. A service cannot start from either later on.
fn temporary(exe: &Path) -> bool {
    let path = exe.to_string_lossy();
    path.starts_with("/Volumes/") || path.contains("/AppTranslocation/")
}

/// None when the user quits.
fn first_home() -> Result<Option<home::Home>> {
    let target = dirs::home_dir()
        .context("No home folder")?
        .join(HOME_FOLDER);
    let home = if target.join(home::MANIFEST).is_file() {
        home::Home::open(&target)?
    } else {
        let question = format!(
            "Afterturn keeps your memory in the folder {}.\n\nIs this your first computer with Afterturn? Start new. If you already have an Afterturn repository, or made an empty one for it, use that.",
            target.display()
        );
        match dialog(&question, &[QUIT, EXISTING, NEW])?.as_deref() {
            Some(NEW) => home::Home::init(&target)?,
            Some(EXISTING) => {
                let Some(address) = ask(
                    "Paste the address of your private repository, such as git@github.com:you/afterturn-home.git",
                )?
                else {
                    return Ok(None);
                };
                setup::clone(&address, &target)?
            }
            _ => return Ok(None),
        }
    };
    home.use_here()?;
    Ok(Some(home))
}

/// Ask with buttons; the last one is the default. None when cancelled.
fn dialog(text: &str, buttons: &[&str]) -> Result<Option<String>> {
    let script = "on run argv
activate
set choices to rest of argv
return button returned of (display dialog (item 1 of argv) with title \"Afterturn\" buttons choices default button (count of choices))
end run";
    let mut arguments = vec![text];
    arguments.extend(buttons);
    osascript(script, &arguments)
}

fn ask(text: &str) -> Result<Option<String>> {
    let script = "on run argv
activate
return text returned of (display dialog (item 1 of argv) with title \"Afterturn\" default answer \"\")
end run";
    osascript(script, &[text])
}

/// The texts travel as arguments, so nothing in them is read as AppleScript.
fn osascript(script: &str, arguments: &[&str]) -> Result<Option<String>> {
    let output = Command::new("osascript")
        .args(["-e", script, "--"])
        .args(arguments)
        .output()
        .context("Cannot show a dialog")?;
    let answer = String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned();
    Ok(output.status.success().then_some(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_homebrew_once_and_after_what_is_there() {
        assert_eq!(
            with_extra_path("/usr/bin:/usr/local/bin"),
            "/usr/bin:/usr/local/bin:/opt/homebrew/bin"
        );
    }

    #[test]
    fn does_not_install_a_service_from_a_disk_image() {
        assert!(temporary(Path::new(
            "/Volumes/Afterturn/Afterturn.app/Contents/MacOS/afterturn"
        )));
        assert!(!temporary(Path::new(
            "/Applications/Afterturn.app/Contents/MacOS/afterturn"
        )));
    }
}
