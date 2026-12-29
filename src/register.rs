//! Register the home's MCP servers in each agent's own settings.
//!
//! An agent's own command does this where it is installed. Copilot in VS Code
//! reads the same file as Copilot CLI but does not bring that command, so for
//! Copilot the file can be written directly.

use crate::{
    home::{Home, expand},
    hooks,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const COPILOT: &str = "copilot";

pub fn copilot_file() -> Result<PathBuf> {
    expand("${COPILOT_HOME:-~/.copilot}/mcp-config.json")
}

/// Where a program is on the PATH. On Windows, npm installs agents as `.cmd`
/// files, which starting a bare name does not find.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let names = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .map(|kind| format!("{program}.{kind}"))
            .to_vec()
    } else {
        vec![program.to_owned()]
    };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|file| file.is_file())
}

/// Print the registration commands, or with `apply` run them.
pub fn run(home: &Home, only: Option<&str>, apply: bool) -> Result<()> {
    if let Some(name) = only {
        ensure!(
            home.manifest.agents.iter().any(|a| a.name == name),
            "No agent named {name} in afterturn.toml"
        );
    }
    for agent in &home.manifest.agents {
        if only.map_or(!agent.enabled, |name| name != agent.name) {
            continue;
        }
        let Some(template) = &agent.mcp_add else {
            continue;
        };
        let name = &agent.name;
        for (server, url) in home.mcp_servers() {
            let command = template.replace("{name}", &server).replace("{url}", &url);
            if !apply {
                println!("{name:<8} {command}");
                continue;
            }
            let mut words = command.split_whitespace();
            let program = words.next().context("mcp_add is empty")?;
            let Some(found) = find_program(program) else {
                // Naming the agent says that it is used here, so its settings may be created.
                if name == COPILOT && only.is_some() {
                    let file = copilot_file()?;
                    let what = match write(&file, &server, &url)? {
                        true => "registered",
                        false => "already registered",
                    };
                    println!("{name:<8} {what} in {}", file.display());
                } else if name == COPILOT {
                    println!(
                        "{name:<8} no {program} command here. For Copilot in VS Code, run: afterturn mcp --agent copilot --apply"
                    );
                } else {
                    println!("{name:<8} not run, {program} is not on the PATH: {command}");
                }
                continue;
            };
            match Command::new(found).args(words).status() {
                Ok(status) if status.success() => println!("{name:<8} registered"),
                Ok(_) => println!("{name:<8} failed: {command}"),
                Err(error) => println!("{name:<8} not run ({error}): {command}"),
            }
        }
    }
    Ok(())
}

/// Put one server into Copilot's file. False if it was already there.
fn write(file: &Path, server: &str, url: &str) -> Result<bool> {
    hooks::change_settings(file, true, |settings| {
        let servers = settings
            .as_object_mut()
            .context("The settings are not a JSON object")?
            .entry("mcpServers")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .context("mcpServers is not a JSON object")?;
        if servers.get(server).and_then(|s| s["url"].as_str()) != Some(url) {
            servers.insert(
                server.to_owned(),
                json!({ "type": "http", "url": url, "tools": ["*"] }),
            );
        }
        Ok(())
    })
}

/// True when the user switched the server off in Copilot, which lasts across sessions.
pub fn copilot_disabled(server: &str) -> bool {
    let read = || -> Option<Value> {
        let file = expand("${COPILOT_HOME:-~/.copilot}/settings.json").ok()?;
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    };
    read()
        .and_then(|settings| settings["disabledMcpServers"].as_array().cloned())
        .is_some_and(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .any(|name| name.eq_ignore_ascii_case(server))
        })
}
