//! The portable agent home: one Git repository with the developer's profile
//! (instructions, skills, MCP entries) and their Afterturn vault.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const MANIFEST: &str = "afterturn.toml";
pub const VAULT_DIR: &str = "vault";
pub const SKILLS_DIR: &str = "profile/skills";
pub const INSTRUCTIONS: &str = "profile/instructions/AGENTS.md";

const DEFAULT_MANIFEST: &str = include_str!("../templates/afterturn.toml");
const DEFAULT_INSTRUCTIONS: &str = include_str!("../templates/AGENTS.md");
const MEMORY_SKILL: &str = include_str!("../templates/afterturn-memory/SKILL.md");
const HOME_GITIGNORE: &str = "\
# Machine-local Afterturn state: search index, runtime, locks and checkout paths.
vault/.afterturn/*
!vault/.afterturn/projects.json

# Editor and OS files. Remove the .obsidian line to share its settings and
# plugins between your computers.
.obsidian/
.trash/
.DS_Store
*.swp
";
/// Git for Windows turns line endings into CRLF by default. Every computer must
/// see the same bytes, because a note's revision is a hash of its file.
const HOME_GITATTRIBUTES: &str = "\
# Text files keep LF line endings on every computer.
* text=auto eol=lf
";
/// What homes made before 2026-12-24 hold.
const OLD_GITIGNORE: &str = "\
# Machine-local Afterturn state: search index, runtime, locks and checkout paths.
vault/.afterturn/*
!vault/.afterturn/projects.json

# Editor and OS files
.obsidian/workspace*.json
vault/.obsidian/workspace*.json
.DS_Store
*.swp
";

/// Bring an older home's `.gitignore` up to date and add a missing
/// `.gitattributes`. What the owner wrote stays, and files Git already tracks
/// stay tracked.
pub fn refresh_git_files(root: &Path) -> Result<()> {
    let attributes = root.join(".gitattributes");
    if !attributes.exists() {
        fs::write(&attributes, HOME_GITATTRIBUTES)?;
    }
    let file = root.join(".gitignore");
    if fs::read_to_string(&file).is_ok_and(|text| text == OLD_GITIGNORE) {
        fs::write(&file, HOME_GITIGNORE)?;
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub serve: ServeSettings,
    #[serde(default)]
    pub handoff: HandoffSettings,
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub mcp: Vec<McpServer>,
}

#[derive(Debug, Deserialize)]
pub struct ServeSettings {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_sync_interval")]
    pub sync_interval_secs: u64,
}

impl Default for ServeSettings {
    fn default() -> Self {
        Self {
            port: default_port(),
            sync_interval_secs: default_sync_interval(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct HandoffSettings {
    /// How long a session may go on changing files before the next request.
    #[serde(default = "default_ask_interval")]
    pub ask_interval_mins: u64,
}

impl Default for HandoffSettings {
    fn default() -> Self {
        Self {
            ask_interval_mins: default_ask_interval(),
        }
    }
}

fn default_ask_interval() -> u64 {
    30
}

fn default_port() -> u16 {
    8765
}

fn default_sync_interval() -> u64 {
    120
}

#[derive(Debug, Deserialize)]
pub struct Agent {
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// Folder where the agent looks for skills, one sub-folder per skill.
    pub skills: Option<String>,
    /// File the agent reads as its global instructions.
    pub instructions: Option<String>,
    /// Command that registers an MCP server, with `{name}` and `{url}` placeholders.
    pub mcp_add: Option<String>,
    /// File that holds the agent's hooks. Known agents have a default.
    pub hooks: Option<String>,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct McpServer {
    pub name: String,
    pub url: String,
}

pub struct Home {
    root: PathBuf,
    pub manifest: Manifest,
}

impl Home {
    /// Create a new home in an empty folder, or in a fresh clone of an empty repository.
    pub fn init(path: &Path) -> Result<Self> {
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let mut entries = root
            .read_dir()?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name());
        ensure!(
            entries.all(|name| name == ".git"),
            "Choose an empty folder (or a fresh clone of an empty repository) for your Afterturn home. Nothing was changed."
        );
        write_new(&root.join(MANIFEST), DEFAULT_MANIFEST)?;
        write_new(&root.join(".gitignore"), HOME_GITIGNORE)?;
        write_new(&root.join(".gitattributes"), HOME_GITATTRIBUTES)?;
        write_new(&root.join(INSTRUCTIONS), DEFAULT_INSTRUCTIONS)?;
        write_new(
            &root.join(SKILLS_DIR).join("afterturn-memory/SKILL.md"),
            MEMORY_SKILL,
        )?;
        crate::vault::Vault::init(&root.join(VAULT_DIR))?;
        if !root.join(".git").exists() {
            git(&root, &["init", "-q", "-b", "main"])?;
        }
        git(&root, &["add", "-A"])?;
        let committed = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["commit", "-q", "-m", "Create Afterturn home"])
            .status()?;
        if !committed.success() {
            eprintln!(
                "The home is ready but not committed. Set git user.name and user.email, then run afterturn sync."
            );
        }
        Self::open(&root)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let root = path
            .canonicalize()
            .with_context(|| format!("Afterturn home not found at {}", path.display()))?;
        let text = fs::read_to_string(root.join(MANIFEST)).with_context(|| {
            format!(
                "{} has no {MANIFEST}. Run afterturn home init in an empty folder.",
                root.display()
            )
        })?;
        let manifest: Manifest = toml::from_str(&text).context("Cannot read afterturn.toml")?;
        Ok(Self { root, manifest })
    }

    /// The home recorded for this machine.
    pub fn current() -> Result<Self> {
        match MachineConfig::load()?.home {
            Some(path) => Self::open(&path),
            None => bail!(
                "No Afterturn home on this machine. Run afterturn home init <folder>, or clone your home repository and run afterturn home use <folder>."
            ),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn vault(&self) -> PathBuf {
        self.root.join(VAULT_DIR)
    }

    pub fn skills(&self) -> PathBuf {
        self.root.join(SKILLS_DIR)
    }

    pub fn instructions(&self) -> PathBuf {
        self.root.join(INSTRUCTIONS)
    }

    pub fn mcp_url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.manifest.serve.port)
    }

    /// MCP servers to register: the manifest's list, which defaults to this Afterturn.
    pub fn mcp_servers(&self) -> Vec<(String, String)> {
        if self.manifest.mcp.is_empty() {
            vec![("afterturn".into(), self.mcp_url())]
        } else {
            self.manifest
                .mcp
                .iter()
                .map(|m| (m.name.clone(), m.url.clone()))
                .collect()
        }
    }

    /// Record this home as the one this machine uses.
    pub fn use_here(&self) -> Result<()> {
        crate::vault::Vault::open(&self.vault())?;
        let mut config = MachineConfig::load()?;
        config.home = Some(self.root.clone());
        config.save()
    }
}

/// Per-machine settings, kept outside the synced home.
#[derive(Default, Deserialize, Serialize)]
pub struct MachineConfig {
    pub home: Option<PathBuf>,
}

impl MachineConfig {
    pub fn dir() -> Result<PathBuf> {
        if let Some(dir) = std::env::var_os("AFTERTURN_CONFIG_DIR") {
            return Ok(dir.into());
        }
        Ok(dirs::config_dir()
            .context("No configuration folder for this user")?
            .join("afterturn"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::dir()?.join("config.json");
        if !path.is_file() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("Cannot read {}", path.display()))
    }

    fn save(&self) -> Result<()> {
        let dir = Self::dir()?;
        fs::create_dir_all(&dir)?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        write_atomic(&dir.join("config.json"), &bytes)
    }
}

/// Expand `~`, `${VAR}` and `${VAR:-fallback}` in a manifest path.
pub fn expand(raw: &str) -> Result<PathBuf> {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find('}')
            .with_context(|| format!("Unclosed variable in {raw}"))?
            + start;
        let inner = &rest[start + 2..end];
        let (name, fallback) = match inner.split_once(":-") {
            Some((name, fallback)) => (name, Some(fallback)),
            None => (inner, None),
        };
        match (std::env::var(name).ok().filter(|v| !v.is_empty()), fallback) {
            (Some(value), _) => out.push_str(&value),
            (None, Some(fallback)) => out.push_str(fallback),
            (None, None) => bail!("{name} is not set (used in {raw})"),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    if out == "~" || out.starts_with("~/") || out.starts_with("~\\") {
        let home = dirs::home_dir().context("No home folder for this user")?;
        return Ok(if out.len() > 2 {
            home.join(&out[2..])
        } else {
            home
        });
    }
    Ok(PathBuf::from(out))
}

/// Replace a small state file in one step, so a reader never sees it half written.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut temp = path.as_os_str().to_os_string();
    temp.push(format!(".{}-{n}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path).with_context(|| format!("Cannot write {}", path.display()))
}

fn write_new(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)?;
    Ok(())
}

pub fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("Git is not installed or not on PATH")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_home_and_variables() -> Result<()> {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand("~/.claude/skills")?, home.join(".claude/skills"));
        assert_eq!(
            expand("${AFTERTURN_SURELY_UNSET:-~/.codex}/skills")?,
            home.join(".codex/skills")
        );
        assert!(expand("${AFTERTURN_SURELY_UNSET}/x").is_err());
        assert_eq!(expand("/abs/path")?, PathBuf::from("/abs/path"));
        Ok(())
    }

    #[test]
    fn default_manifest_parses() -> Result<()> {
        let manifest: Manifest = toml::from_str(DEFAULT_MANIFEST)?;
        assert!(manifest.agents.iter().any(|a| a.name == "claude"));
        assert!(manifest.agents.iter().any(|a| a.name == "codex"));
        assert!(manifest.agents.iter().any(|a| a.name == "copilot"));
        Ok(())
    }

    #[test]
    fn init_refuses_existing_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("notes.md"), "keep")?;
        assert!(Home::init(dir.path()).is_err());
        assert_eq!(fs::read_to_string(dir.path().join("notes.md"))?, "keep");
        Ok(())
    }
}
