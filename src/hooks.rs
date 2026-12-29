//! Add Afterturn's session hooks to each agent's own settings.

use crate::{
    home::{Agent, Home, expand, write_atomic},
    session::Client,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const TIMEOUT_SECS: u64 = 15;

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Unchanged,
    Added,
    Removed,
}

pub struct Step {
    pub agent: String,
    pub file: PathBuf,
    pub change: Change,
}

/// Add, or with `remove` take out, Afterturn's hooks for the selected agents.
/// Everything else in the agents' files is kept. Nothing is written unless `apply`.
pub fn install(home: &Home, only: Option<&str>, remove: bool, apply: bool) -> Result<Vec<Step>> {
    if let Some(name) = only {
        let agent = home.manifest.agents.iter().find(|a| a.name == name);
        ensure!(agent.is_some(), "No agent named {name} in afterturn.toml");
        ensure!(
            Client::named(name).is_some(),
            "Afterturn has no hooks for {name}. It supports claude, codex and copilot."
        );
    }
    let exe = std::env::current_exe().context("Cannot locate the afterturn executable")?;
    let exe = exe.to_string_lossy();
    let mut steps = Vec::new();
    for agent in &home.manifest.agents {
        let selected = only.map_or(agent.enabled, |name| name == agent.name);
        let Some(client) = Client::named(&agent.name).filter(|_| selected) else {
            continue;
        };
        let file = location(agent, client)?;
        let change = update(&file, client, &exe, remove, apply)?;
        steps.push(Step {
            agent: agent.name.clone(),
            file,
            change,
        });
    }
    Ok(steps)
}

fn location(agent: &Agent, client: Client) -> Result<PathBuf> {
    // Homes created before hooks existed do not name the file.
    expand(agent.hooks.as_deref().unwrap_or(match client {
        Client::Claude => "~/.claude/settings.json",
        Client::Codex => "${CODEX_HOME:-~/.codex}/hooks.json",
        Client::Copilot => "${COPILOT_HOME:-~/.copilot}/hooks/afterturn.json",
    }))
}

fn update(file: &Path, client: Client, exe: &str, remove: bool, apply: bool) -> Result<Change> {
    let changed = change_settings(file, apply, |settings| edit(settings, client, exe, remove))?;
    Ok(match (changed, remove) {
        (false, _) => Change::Unchanged,
        (true, true) => Change::Removed,
        (true, false) => Change::Added,
    })
}

/// Edit an agent's JSON settings, keeping a copy of the file as it was. Says
/// whether the edit changes anything, and writes it only with `apply`.
pub fn change_settings(
    file: &Path,
    apply: bool,
    edit: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<bool> {
    // Follow a link, for example into a dotfiles repository, instead of replacing it.
    let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
    let existing = match fs::read(&file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("Cannot read {}", file.display())),
    };
    let before: Value = match existing.as_deref() {
        Some(bytes) if !bytes.trim_ascii().is_empty() => serde_json::from_slice(bytes)
            .with_context(|| format!("{} is not plain JSON. It was not changed", file.display()))?,
        _ => json!({}),
    };
    let mut after = before.clone();
    edit(&mut after).with_context(|| format!("{} was not changed", file.display()))?;
    if after == before {
        return Ok(false);
    }
    if apply {
        let folder = file.parent().context("The settings file has a folder")?;
        fs::create_dir_all(folder)?;
        if existing.is_some() {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%3f");
            let mut aside = file.as_os_str().to_os_string();
            aside.push(format!(".before-afterturn-{stamp}"));
            fs::copy(&file, &aside).context("Cannot back up the agent's settings")?;
        }
        let mut bytes = serde_json::to_vec_pretty(&after)?;
        bytes.push(b'\n');
        let permissions = fs::metadata(&file).map(|meta| meta.permissions()).ok();
        write_atomic(&file, &bytes)?;
        if let Some(permissions) = permissions {
            fs::set_permissions(&file, permissions)?;
        }
    }
    Ok(true)
}

fn edit(settings: &mut Value, client: Client, exe: &str, remove: bool) -> Result<()> {
    let root = settings
        .as_object_mut()
        .context("The settings are not a JSON object")?;
    if remove && !root.contains_key("hooks") {
        return Ok(());
    }
    if client == Client::Copilot && !remove {
        root.entry("version").or_insert(json!(1));
    }
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks is not a JSON object")?;
    let events = match client {
        Client::Copilot => [("sessionStart", "session-start"), ("agentStop", "stop")],
        Client::Claude | Client::Codex => [("SessionStart", "session-start"), ("Stop", "stop")],
    };
    for (event, argument) in events {
        let arguments = format!("hook {argument} --agent {}", client.name());
        let wanted = entry(client, exe, &arguments);
        edit_event(hooks, event, &arguments, (!remove).then_some(wanted))?;
    }
    if hooks.is_empty() {
        root.shift_remove("hooks");
    }
    Ok(())
}

/// Replace Afterturn's entry for one event and leave the others alone.
fn edit_event(
    hooks: &mut Map<String, Value>,
    event: &str,
    arguments: &str,
    wanted: Option<Value>,
) -> Result<()> {
    let Some(list) = hooks.get_mut(event) else {
        if let Some(wanted) = wanted {
            hooks.insert(event.into(), json!([wanted]));
        }
        return Ok(());
    };
    let list = list
        .as_array_mut()
        .with_context(|| format!("hooks.{event} is not a list"))?;
    if let Some(wanted) = &wanted
        && list
            .iter()
            .filter(|item| is_ours(item, arguments))
            .eq([wanted])
    {
        return Ok(());
    }
    list.retain_mut(|item| {
        if is_ours(item, arguments) {
            return false;
        }
        // Someone may have grouped our command with theirs.
        if let Some(group) = item.get_mut("hooks").and_then(Value::as_array_mut) {
            group.retain(|hook| !is_ours(hook, arguments));
        }
        true
    });
    list.extend(wanted);
    if list.is_empty() {
        hooks.shift_remove(event);
    }
    Ok(())
}

/// True for our command, or a group that holds nothing else.
fn is_ours(item: &Value, arguments: &str) -> bool {
    if let Some(group) = item.get("hooks").and_then(Value::as_array) {
        return !group.is_empty() && group.iter().all(|hook| is_ours(hook, arguments));
    }
    ["command", "bash"].iter().any(|key| {
        item.get(key)
            .and_then(Value::as_str)
            .is_some_and(|text| text.contains("afterturn") && text.ends_with(arguments))
    })
}

fn entry(client: Client, exe: &str, arguments: &str) -> Value {
    let command = format!("\"{exe}\" {arguments}");
    match client {
        Client::Copilot => json!({
            "type": "command",
            "bash": command,
            "powershell": format!("& {command}"),
            "timeoutSec": TIMEOUT_SECS,
        }),
        Client::Claude | Client::Codex => json!({
            "hooks": [{"type": "command", "command": command, "timeout": TIMEOUT_SECS}],
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/opt/bin/afterturn";

    #[test]
    fn keeps_other_settings_and_is_idempotent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("settings.json");
        let original = json!({
            "zeta": 1,
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "say done"}]}],
                "PreToolUse": [{"matcher": "Bash", "hooks": []}],
            },
            "alpha": true,
        });
        fs::write(&file, serde_json::to_vec(&original)?)?;

        assert_eq!(
            update(&file, Client::Claude, EXE, false, false)?,
            Change::Added
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&file)?)?,
            original
        );

        assert_eq!(
            update(&file, Client::Claude, EXE, false, true)?,
            Change::Added
        );
        let text = fs::read_to_string(&file)?;
        assert!(text.find("zeta") < text.find("alpha"), "order is kept");
        let settings: Value = serde_json::from_str(&text)?;
        assert_eq!(settings["hooks"]["Stop"][0], original["hooks"]["Stop"][0]);
        assert_eq!(
            settings["hooks"]["Stop"][1]["hooks"][0]["command"],
            "\"/opt/bin/afterturn\" hook stop --agent claude"
        );
        assert_eq!(
            update(&file, Client::Claude, EXE, false, true)?,
            Change::Unchanged
        );

        // A moved binary replaces the entry instead of adding a second one.
        update(&file, Client::Claude, "/new/afterturn", false, true)?;
        let settings: Value = serde_json::from_slice(&fs::read(&file)?)?;
        assert_eq!(settings["hooks"]["Stop"].as_array().map(Vec::len), Some(2));

        assert_eq!(
            update(&file, Client::Claude, EXE, true, true)?,
            Change::Removed
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&file)?)?,
            original
        );
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_plain_json_is_left_alone() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("settings.json");
        for text in ["{ // comment\n}", "[]", "{\"hooks\": []}"] {
            fs::write(&file, text)?;
            assert!(update(&file, Client::Claude, EXE, false, true).is_err());
            assert_eq!(fs::read_to_string(&file)?, text);
        }
        Ok(())
    }

    #[test]
    fn copilot_gets_its_own_format() -> Result<()> {
        let mut settings = json!({});
        edit(&mut settings, Client::Copilot, EXE, false)?;
        assert_eq!(settings["version"], 1);
        assert_eq!(
            settings["hooks"]["agentStop"][0]["powershell"],
            "& \"/opt/bin/afterturn\" hook stop --agent copilot"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_file_stays_linked_and_private() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let real = dir.path().join("dotfiles.json");
        let link = dir.path().join("settings.json");
        fs::write(&real, "{}")?;
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600))?;
        std::os::unix::fs::symlink(&real, &link)?;
        update(&link, Client::Codex, EXE, false, true)?;
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert!(fs::read_to_string(&real)?.contains("hook stop --agent codex"));
        assert_eq!(fs::metadata(&real)?.permissions().mode() & 0o777, 0o600);
        Ok(())
    }
}
