//! Run `afterturn serve --sync` in the background when the user logs in.

use anyhow::{Context, Result, bail};
use std::{fs, path::PathBuf, process::Command, thread::sleep, time::Duration};

const LABEL: &str = "dev.afterturn.serve";

pub struct Plan {
    /// Service definition to write, if this platform uses one.
    pub file: Option<(PathBuf, String)>,
    /// Commands that load or remove the service.
    pub commands: Vec<Vec<String>>,
}

fn executable() -> Result<PathBuf> {
    std::env::current_exe().context("Cannot locate the afterturn executable")
}

/// PATH as seen now, so the service finds git like this shell does.
fn path_now() -> String {
    std::env::var("PATH").unwrap_or_default()
}

pub fn install_plan() -> Result<Plan> {
    let exe = executable()?;
    let exe = exe.to_string_lossy();
    if cfg!(target_os = "macos") {
        let home = dirs::home_dir().context("No home folder")?;
        let plist = home.join(format!("Library/LaunchAgents/{LABEL}.plist"));
        let log = home.join("Library/Logs/afterturn.log");
        let body = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>serve</string><string>--sync</string></array>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>{path}</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
            exe = xml(&exe),
            path = xml(&path_now()),
            log = xml(&log.to_string_lossy()),
        );
        let domain = format!("gui/{}", uid()?);
        Ok(Plan {
            commands: vec![
                vec![
                    "launchctl".into(),
                    "bootout".into(),
                    format!("{domain}/{LABEL}"),
                ],
                vec![
                    "launchctl".into(),
                    "bootstrap".into(),
                    domain,
                    plist.to_string_lossy().into_owned(),
                ],
            ],
            file: Some((plist, body)),
        })
    } else if cfg!(windows) {
        Ok(Plan {
            file: None,
            commands: vec![vec![
                "schtasks".into(),
                "/Create".into(),
                "/F".into(),
                "/SC".into(),
                "ONLOGON".into(),
                "/TN".into(),
                "Afterturn".into(),
                "/TR".into(),
                format!("\"{exe}\" serve --sync"),
            ]],
        })
    } else {
        let unit = dirs::config_dir()
            .context("No configuration folder")?
            .join("systemd/user/afterturn.service");
        let body = format!(
            "[Unit]\nDescription=Afterturn agent home\nAfter=network-online.target\n\n[Service]\nExecStart=\"{exe}\" serve --sync\nEnvironment=\"PATH={}\"\nRestart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n",
            path_now()
        );
        Ok(Plan {
            file: Some((unit, body)),
            commands: vec![
                vec!["systemctl".into(), "--user".into(), "daemon-reload".into()],
                vec![
                    "systemctl".into(),
                    "--user".into(),
                    "enable".into(),
                    "--now".into(),
                    "afterturn.service".into(),
                ],
            ],
        })
    }
}

pub fn uninstall_plan() -> Result<Plan> {
    if cfg!(target_os = "macos") {
        let plist = dirs::home_dir()
            .context("No home folder")?
            .join(format!("Library/LaunchAgents/{LABEL}.plist"));
        Ok(Plan {
            commands: vec![vec![
                "launchctl".into(),
                "bootout".into(),
                format!("gui/{}/{LABEL}", uid()?),
            ]],
            file: Some((plist, String::new())),
        })
    } else if cfg!(windows) {
        Ok(Plan {
            file: None,
            commands: vec![vec![
                "schtasks".into(),
                "/Delete".into(),
                "/F".into(),
                "/TN".into(),
                "Afterturn".into(),
            ]],
        })
    } else {
        let unit = dirs::config_dir()
            .context("No configuration folder")?
            .join("systemd/user/afterturn.service");
        Ok(Plan {
            commands: vec![vec![
                "systemctl".into(),
                "--user".into(),
                "disable".into(),
                "--now".into(),
                "afterturn.service".into(),
            ]],
            file: Some((unit, String::new())),
        })
    }
}

/// Write the service file and run the commands. `bootout` of a service that is
/// not loaded fails harmlessly, so its result is ignored.
pub fn apply(plan: &Plan, install: bool) -> Result<()> {
    if install && let Some((path, body)) = &plan.file {
        fs::create_dir_all(path.parent().expect("service file has a folder"))?;
        fs::write(path, body)?;
    }
    for command in &plan.commands {
        let step = command.get(1).map(String::as_str);
        // A service that is still stopping cannot be loaded again yet.
        let mut tries = if step == Some("bootstrap") { 20 } else { 1 };
        loop {
            let status = Command::new(&command[0])
                .args(&command[1..])
                .status()
                .with_context(|| format!("Cannot run {}", command[0]))?;
            if status.success() || step == Some("bootout") {
                break;
            }
            tries -= 1;
            if tries == 0 {
                bail!("{} failed", command.join(" "));
            }
            sleep(Duration::from_millis(250));
        }
    }
    if !install && let Some((path, _)) = &plan.file {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

fn uid() -> Result<String> {
    let out = Command::new("id")
        .arg("-u")
        .output()
        .context("Cannot run id -u")?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    #[test]
    fn plan_runs_serve_with_sync() -> anyhow::Result<()> {
        let plan = super::install_plan()?;
        let text = match &plan.file {
            Some((_, body)) => body.clone(),
            None => plan.commands.concat().join(" "),
        };
        assert!(text.contains("serve") && text.contains("--sync"), "{text}");
        Ok(())
    }
}
