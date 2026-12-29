//! Check every connection a handoff depends on and say how to repair it.
//! Nothing is changed.

use crate::{
    git,
    home::{Agent, Home, expand, git as run_git},
    hooks, link,
    memory::{Doc, FOLDERS},
    records::note_path,
    register, secrets,
    session::{self, Client},
    sync::listed,
    vault::Vault,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const LOCAL_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_SCANNED_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
struct Report {
    failed: usize,
    warned: usize,
}

impl Report {
    fn ok(&self, area: &str, text: impl AsRef<str>) {
        self.print("ok", area, text.as_ref());
    }

    fn warn(&mut self, area: &str, text: impl AsRef<str>) {
        self.warned += 1;
        self.print("warn", area, text.as_ref());
    }

    fn fail(&mut self, area: &str, text: impl AsRef<str>) {
        self.failed += 1;
        self.print("FAIL", area, text.as_ref());
    }

    fn print(&self, level: &str, area: &str, text: &str) {
        let text = text.replace('\n', &format!("\n{:16}", ""));
        println!("{level:<5} {area:<9} {text}");
    }
}

/// Print every check. False when something is broken.
pub fn run() -> bool {
    let mut report = Report::default();
    match Home::current() {
        Ok(home) => {
            report.ok("home", home.root().display().to_string());
            let projects = projects(&home, &mut report);
            service(&home, &projects, &mut report);
            remote(&home, &mut report);
            agents(&home, &mut report);
            edited_files(&home, &mut report);
            stored_secrets(&home, &mut report);
        }
        Err(error) => report.fail("home", format!("{error:#}")),
    }
    println!(
        "\n{}",
        match (report.failed, report.warned) {
            (0, 0) => "Everything works.".to_owned(),
            (failed, warned) => format!("{failed} broken, {warned} to look at."),
        }
    );
    report.failed == 0
}

fn projects(home: &Home, report: &mut Report) -> Vec<String> {
    let vault = match Vault::open(&home.vault()) {
        Ok(vault) => vault,
        Err(error) => {
            report.fail("vault", format!("{error:#}"));
            return Vec::new();
        }
    };
    for project in vault.projects().filter(|p| p.id != crate::vault::PERSONAL) {
        match &project.repo {
            None => report.ok(
                "project",
                format!("{}: no checkout on this computer, so its hooks stay silent", project.id),
            ),
            Some(repo) if git::repository(repo).is_none() => report.fail(
                "project",
                format!(
                    "{0}: {1} is not a Git checkout\nRun: afterturn project add {0} --repo <checkout>",
                    project.id,
                    repo.display()
                ),
            ),
            Some(repo) => report.ok("project", format!("{}: {}", project.id, repo.display())),
        }
    }
    vault.projects().map(|p| p.id.clone()).collect()
}

fn service(home: &Home, projects: &[String], report: &mut Report) {
    let port = home.manifest.serve.port;
    let status = match get(port, "/api/sync") {
        Ok(status) => status,
        Err(error) => {
            report.fail(
                "service",
                format!(
                    "no Afterturn on port {port}: {error:#}\nAgents cannot save or search. Run: afterturn service install"
                ),
            );
            return;
        }
    };
    match initialize(port) {
        Ok(()) => report.ok("service", format!("MCP answers on port {port}")),
        Err(error) => report.fail("service", format!("MCP does not answer: {error:#}")),
    }
    if let Ok(served) = get(port, "/api/projects") {
        let mut served: Vec<_> = served["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|project| project["id"].as_str())
            .collect();
        let mut known: Vec<_> = projects.iter().map(String::as_str).collect();
        served.sort_unstable();
        known.sort_unstable();
        if served != known {
            report.fail(
                "service",
                "the running service has a different project list. Restart it",
            );
        }
    }
    if let Some(error) = status["error"].as_str() {
        report.fail("sync", format!("the last background sync failed\n{error}"));
    } else if status["enabled"] != true {
        report.warn(
            "sync",
            "the service runs without --sync, so changes stay on this computer until afterturn sync",
        );
    } else if let Some(at) = status["synced_at"].as_str() {
        report.ok("sync", format!("last synced {at}"));
    }
}

fn remote(home: &Home, report: &mut Report) {
    let root = home.root();
    match run_git(root, &["remote"]) {
        Ok(remotes) if remotes.trim().is_empty() => {
            report.warn(
                "remote",
                "none, so the home has no copy elsewhere\nRun: git remote add origin <url> in the home",
            );
            return;
        }
        Ok(_) => {}
        Err(error) => {
            report.fail("remote", format!("{error:#}"));
            return;
        }
    }
    match reach_remote(root) {
        Ok(()) => report.ok("remote", "reachable"),
        Err(error) => report.fail("remote", format!("{error:#}")),
    }
}

fn reach_remote(root: &Path) -> Result<()> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-remote", "-q"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let until = Instant::now() + REMOTE_TIMEOUT;
    loop {
        match child.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(_) => bail!("Git cannot read it. Run git fetch in the home to see why"),
            None if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("no answer within {} seconds", REMOTE_TIMEOUT.as_secs());
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn agents(home: &Home, report: &mut Report) {
    for agent in home.manifest.agents.iter().filter(|a| a.enabled) {
        let name = agent.name.as_str();
        let client = Client::named(name);
        let registered = client.map(|client| registered_urls(home, client));
        let known = matches!(&registered, Some(Ok(urls)) if urls.iter().any(Option::is_some));
        if !known && register::find_program(program(agent)).is_none() {
            report.ok(
                name,
                match client {
                    Some(Client::Copilot) => {
                        "no copilot command here, skipped. If you use Copilot in VS Code, run: afterturn mcp --agent copilot --apply"
                    }
                    _ => "not installed here, skipped",
                },
            );
            continue;
        }
        match registered {
            Some(Ok(found)) => {
                for ((server, url), found) in home.mcp_servers().iter().zip(found) {
                    match found {
                        Some(_)
                            if client == Some(Client::Copilot)
                                && register::copilot_disabled(server) =>
                        {
                            report.fail(
                                name,
                                format!("MCP server {server} is switched off in Copilot\nRun: copilot mcp enable {server}"),
                            )
                        }
                        Some(found) if found == *url => {
                            report.ok(name, format!("MCP server {server} registered"))
                        }
                        Some(found) => report.fail(
                            name,
                            format!("MCP server {server} points to {found}, not {url}"),
                        ),
                        None => report.fail(
                            name,
                            format!("MCP server {server} is not registered\nRun: afterturn mcp --agent {name} --apply"),
                        ),
                    }
                }
            }
            Some(Err(error)) => report.warn(name, format!("cannot check MCP: {error:#}")),
            None => {}
        }
        links(home, name, report);
        if let Some(client) = client {
            hook(home, client, report);
        }
    }
}

fn program(agent: &Agent) -> &str {
    agent
        .mcp_add
        .as_deref()
        .and_then(|command| command.split_whitespace().next())
        .unwrap_or(&agent.name)
}

fn links(home: &Home, agent: &str, report: &mut Report) {
    let options = link::Options {
        dry_run: true,
        replace: false,
    };
    match link::link(home, Some(agent), options) {
        Ok(steps) => {
            let pending: Vec<_> = steps
                .iter()
                .filter(|step| step.outcome != link::Outcome::Unchanged)
                .map(|step| step.target.display().to_string())
                .collect();
            if pending.is_empty() {
                report.ok(agent, "skills and instructions linked");
            } else {
                report.warn(
                    agent,
                    format!(
                        "not linked to the home; afterturn link --dry-run shows why\n{}",
                        listed(&pending)
                    ),
                );
            }
        }
        Err(error) => report.warn(agent, format!("cannot check links: {error:#}")),
    }
}

fn hook(home: &Home, client: Client, report: &mut Report) {
    let name = client.name();
    match hooks::install(home, Some(name), false, false) {
        Ok(steps) if steps.iter().all(|s| s.change == hooks::Change::Unchanged) => {}
        Ok(_) => {
            report.warn(
                name,
                format!("hooks missing or for another afterturn program\nRun: afterturn hooks --agent {name} --apply"),
            );
            return;
        }
        Err(error) => {
            report.fail(name, format!("cannot check hooks: {error:#}"));
            return;
        }
    }
    match session::last_run(client) {
        Some(run) => {
            let at = run.at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M");
            match run.error {
                Some(error) => report.fail(name, format!("the hook failed at {at}\n{error}")),
                None => report.ok(name, format!("hooks last ran at {at}")),
            }
        }
        None => report.warn(
            name,
            match client {
                Client::Codex => {
                    "hooks installed but have never run. Approve them with /hooks in Codex, then start a session"
                }
                _ => "hooks installed but have never run. Start a session to try them",
            },
        ),
    }
}

/// The URL each of the home's MCP servers has in the agent's own settings.
fn registered_urls(home: &Home, client: Client) -> Result<Vec<Option<String>>> {
    let file: PathBuf = match client {
        Client::Claude => expand("${CLAUDE_CONFIG_DIR:-~}/.claude.json")?,
        Client::Codex => expand("${CODEX_HOME:-~/.codex}/config.toml")?,
        Client::Copilot => register::copilot_file()?,
    };
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("Cannot read {}", file.display())),
    };
    // Parser errors can quote the file, which may hold other tools' credentials.
    let unreadable = || anyhow::anyhow!("{} cannot be parsed", file.display());
    let (settings, key): (Value, _) = match client {
        Client::Codex => (
            toml::from_str(&text).map_err(|_| unreadable())?,
            "mcp_servers",
        ),
        _ if text.trim().is_empty() => (Value::Null, "mcpServers"),
        _ => (
            serde_json::from_str(&text).map_err(|_| unreadable())?,
            "mcpServers",
        ),
    };
    Ok(home
        .mcp_servers()
        .iter()
        .map(|(name, _)| settings[key][name]["url"].as_str().map(str::to_owned))
        .collect())
}

/// Notes made, moved or renamed in another editor that Afterturn cannot follow.
fn edited_files(home: &Home, report: &mut Report) {
    let Ok(vault) = Vault::open(&home.vault()) else {
        return;
    };
    let mut files = Vec::new();
    markdown_below(&home.vault(), "", &mut files);
    let (mut unread, mut broken) = (Vec::new(), Vec::new());
    for file in files {
        let inside = file
            .strip_prefix("projects/")
            .and_then(|rest| rest.split_once('/'))
            .filter(|(id, _)| vault.project(id).is_some());
        let Some((id, record)) = inside else {
            unread.push(file);
            continue;
        };
        let folder = record.split('/').next().unwrap_or_default();
        if folder == "assets" {
            continue;
        }
        let read = match folder {
            "notes" | "decisions" => note_path(record).is_ok(),
            _ => FOLDERS.contains(&folder) && record.split('/').count() == 2,
        };
        if !read {
            unread.push(file);
            continue;
        }
        let Ok(bytes) = fs::read(home.vault().join(&file)) else {
            continue;
        };
        let doc = Doc::parse(record, &bytes);
        for key in ["superseded_by", "references", "records"] {
            for target in doc.list(key) {
                let known = ["notes/", "decisions/", "artifacts/"]
                    .iter()
                    .any(|folder| target.starts_with(folder));
                if known && !vault.folder(id).join(&target).is_file() {
                    broken.push(format!("{file}: {key} names {target}"));
                }
            }
        }
    }
    if !unread.is_empty() {
        report.warn(
            "notes",
            format!(
                "Afterturn does not read these. Move each one directly into a project's notes or decisions folder, with a name without : ? # %\n{}",
                listed(&unread)
            ),
        );
    }
    if !broken.is_empty() {
        report.warn(
            "notes",
            format!(
                "these name a record that was renamed or deleted. Correct the path in the file\n{}",
                listed(&broken)
            ),
        );
    }
    if unread.is_empty() && broken.is_empty() {
        report.ok("notes", "every Markdown file in the vault is read");
    }
}

fn markdown_below(folder: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Hidden folders hold editor settings and Afterturn's own state.
        if name.starts_with('.') {
            continue;
        }
        let path = format!("{prefix}{name}");
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => markdown_below(&entry.path(), &format!("{path}/"), out),
            Ok(kind) if kind.is_file() && name.ends_with(".md") => out.push(path),
            _ => {}
        }
    }
}

/// Credentials that reached the home before Afterturn looked for them.
fn stored_secrets(home: &Home, report: &mut Report) {
    let root = home.root();
    let list = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let files = match run_git(root, &list) {
        Ok(files) => files,
        Err(error) => {
            report.fail("secrets", format!("cannot list the home: {error:#}"));
            return;
        }
    };
    let mut found = Vec::new();
    for name in files.split('\0').filter(|name| !name.is_empty()) {
        let path = root.join(name);
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_SCANNED_BYTES) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        found.extend(
            secrets::lines(&text)
                .into_iter()
                .map(|(line, kind)| format!("{name}:{line} ({kind})")),
        );
    }
    if found.is_empty() {
        report.ok("secrets", "none recognized in the home's files");
    } else {
        report.warn(
            "secrets",
            format!(
                "these look like passwords or tokens. Remove them, and replace any real one: Git history keeps what was synced\n{}",
                listed(&found)
            ),
        );
    }
}

fn get(port: u16, path: &str) -> Result<Value> {
    let reply = exchange(port, &format!("GET {path} HTTP/1.1\r\n"), "", |_| false)?;
    serde_json::from_str(body(&reply)).context("another program uses this port")
}

fn body(reply: &str) -> &str {
    reply.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

/// Open an MCP session the way an agent does, then close it.
fn initialize(port: u16) -> Result<()> {
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "afterturn-doctor", "version": env!("CARGO_PKG_VERSION")},
        },
    })
    .to_string();
    let head = "POST /mcp HTTP/1.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n";
    // The reply is a stream that may stay open after the answer.
    let answered = |reply: &str| reply.contains("\"serverInfo\"");
    let reply = exchange(port, head, &request, answered)?;
    if !answered(&reply) {
        bail!("{}", reply.lines().next().unwrap_or("empty reply"));
    }
    let session = reply.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        name.eq_ignore_ascii_case("mcp-session-id").then_some(value)
    });
    if let Some(session) = session {
        let head = format!("DELETE /mcp HTTP/1.1\r\nMcp-Session-Id: {session}\r\n");
        let _ = exchange(port, &head, "", |_| false);
    }
    Ok(())
}

fn exchange(port: u16, head: &str, body: &str, done: impl Fn(&str) -> bool) -> Result<String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, LOCAL_TIMEOUT)?;
    stream.set_read_timeout(Some(LOCAL_TIMEOUT))?;
    stream.set_write_timeout(Some(LOCAL_TIMEOUT))?;
    write!(
        stream,
        "{head}Host: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut reply = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let read = stream.read(&mut chunk)?;
        reply.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&reply);
        if read == 0 || done(&text) {
            return Ok(text.into_owned());
        }
    }
}
