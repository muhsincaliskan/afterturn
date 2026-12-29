//! Memory for agents that run in a vendor's cloud and cannot reach this computer.
//!
//! The home holds everything, so it is not what a cloud session gets. A second
//! private repository, the cloud memory, holds only the projects the developer
//! chose, the Personal notes they give to agents, and their profile. Each sync
//! publishes changes to it and takes back what cloud agents wrote.
//!
//! Project records travel both ways. Everything else, Personal included, only
//! goes out: nothing written in the cloud changes the developer's own notes,
//! instructions or skills. A record changed on both sides is left alone and
//! reported until the developer says which version to keep.
//!
//! The checkout of that repository is a cache. Every run starts from the
//! remote's state, and what was last exchanged is remembered only after a push.

use crate::{
    home::{Home, INSTRUCTIONS, MANIFEST, MachineConfig, VAULT_DIR, git, write_atomic},
    memory::{Doc, is_record_name},
    records::{Handoff, is_shared},
    sync::{listed, staged_secrets},
    vault::{PERSONAL, Vault},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// The choice of what goes to the cloud. Synced with the home.
const CONFIG: &str = "cloud.json";
const GUIDE: &str = include_str!("../templates/CLOUD.md");
const REGISTRY: &str = "vault/.afterturn/projects.json";
const PROFILE: &str = "profile";
const HANDOFFS: &str = "handoffs";
const ASSETS: &str = "assets";
/// Suggestions stay out: no agent sees them before the developer decides.
const FOLDERS: [&str; 5] = ["notes", "decisions", HANDOFFS, "tools", "artifacts"];
const MAX_ASSET: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Config {
    pub url: String,
    /// Project ID to the GitHub repository of its code, when known.
    #[serde(default)]
    pub projects: BTreeMap<String, Option<String>>,
}

impl Config {
    pub fn load(home: &Path) -> Result<Option<Self>> {
        match fs::read(home.join(CONFIG)) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).with_context(|| format!("Cannot read {CONFIG}"))?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Cannot read {CONFIG}")),
        }
    }

    pub fn require(home: &Path) -> Result<Self> {
        Self::load(home)?.context("No cloud memory yet. Run afterturn cloud init first.")
    }

    fn save(&self, home: &Path) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        write_atomic(&home.join(CONFIG), &bytes)
    }

    /// The repository's name, as a cloud session shows it.
    fn name(&self) -> &str {
        let url = self.url.trim_end_matches('/');
        let url = url.strip_suffix(".git").unwrap_or(url);
        url.rsplit(['/', ':', '\\']).next().unwrap_or(url)
    }
}

pub fn init(home: &Home, url: &str) -> Result<()> {
    ensure!(!url.trim().is_empty(), "Give the repository's URL");
    if let Some(current) = Config::load(home.root())? {
        ensure!(
            current.url == url,
            "This home already uses {} as its cloud memory. To change it, edit {CONFIG} in the home.",
            current.url
        );
        return Ok(());
    }
    if let Ok(remotes) = git(home.root(), &["remote", "-v"]) {
        ensure!(
            !remotes.split_whitespace().any(|part| part == url),
            "That is the home's own repository, which holds all of your notes. Use a separate private one."
        );
    }
    let config = Config {
        url: url.to_owned(),
        projects: BTreeMap::new(),
    };
    checkout(&config)?;
    config.save(home.root())
}

/// Choose whether these projects go to the cloud.
pub fn choose(home: &Home, projects: &[String], include: bool) -> Result<()> {
    let mut config = Config::require(home.root())?;
    let vault = Vault::open(&home.vault())?;
    for id in projects {
        ensure!(
            id != PERSONAL,
            "Personal is never sent as a whole. A Personal note goes to the cloud when you turn on Give to agents for it."
        );
        if include {
            let project = vault
                .project(id)
                .with_context(|| format!("Unknown project {id}"))?;
            let code = project.repo.as_deref().and_then(github_name);
            let known = config.projects.remove(id).flatten();
            config.projects.insert(id.clone(), code.or(known));
        } else {
            ensure!(
                config.projects.remove(id).is_some(),
                "{id} does not go to the cloud"
            );
        }
    }
    config.save(home.root())
}

/// `owner/name` of a checkout's GitHub remote. Other remotes are left out,
/// because their address may say more than the cloud should know.
fn github_name(repo: &Path) -> Option<String> {
    let url = git(repo, &["remote", "get-url", "origin"]).ok()?;
    let (_, path) = url.trim().split_once("github.com")?;
    let path = path.trim_start_matches([':', '/']);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let valid = path.split('/').count() == 2
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    valid.then(|| path.to_owned())
}

/// Titles of the Personal notes that go along.
pub fn personal_titles(home: &Home) -> Result<Vec<String>> {
    let folder = Vault::open(&home.vault())?.folder(PERSONAL);
    let mut titles: Vec<_> = shared_notes(&folder)?
        .into_iter()
        .map(|(_, doc)| doc.title)
        .collect();
    titles.sort();
    Ok(titles)
}

/// A script for the setup field of a cloud environment. It only tells the
/// agent where its memory is, so it needs no network and no installed tool.
pub fn setup_script(config: &Config) -> String {
    include_str!("../templates/cloud-setup.sh").replace("{repository}", config.name())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files written to or removed from the cloud memory.
    pub published: usize,
    /// Records taken into the home.
    pub taken: Vec<String>,
    /// Records that changed on both sides. Nothing was done with them.
    pub conflicts: Vec<String>,
    /// What came from the cloud and was not taken, with the reason.
    pub refused: Vec<String>,
}

type Files = BTreeMap<String, Vec<u8>>;
/// Path to the hash of the content that both sides had.
type Exchanged = BTreeMap<String, String>;

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn machine_folder() -> Result<PathBuf> {
    let folder = MachineConfig::dir()?.join("cloud");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

fn key(config: &Config) -> String {
    hash(config.url.as_bytes())[..16].to_owned()
}

/// This machine's checkout of the cloud memory, cloned when it is missing.
fn checkout(config: &Config) -> Result<PathBuf> {
    let folder = machine_folder()?;
    let root = folder.join(key(config));
    if !root.join(".git").exists() {
        let target = root.to_string_lossy();
        git(
            &folder,
            &[
                "clone",
                "-q",
                "-c",
                "core.autocrlf=false",
                "--",
                &config.url,
                &target,
            ],
        )
        .context("Cannot clone the cloud memory")?;
        if git(&root, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
            git(&root, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
        }
    }
    Ok(root)
}

/// Files below `folder`, by path relative to `root`. Links are left out.
fn walk(root: &Path, folder: &str, out: &mut Files) -> Result<()> {
    let Ok(entries) = fs::read_dir(root.join(folder)) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
            continue;
        };
        let path = format!("{folder}/{name}");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(root, &path, out)?;
        } else if kind.is_file() {
            out.insert(path, fs::read(entry.path())?);
        }
    }
    Ok(())
}

fn project_folder(id: &str) -> String {
    format!("{VAULT_DIR}/projects/{id}")
}

/// Project and path inside it, for a file that may travel both ways.
fn record_of<'a>(config: &Config, path: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = path.strip_prefix(VAULT_DIR)?.strip_prefix("/projects/")?;
    let (project, inside) = rest.split_once('/')?;
    let (folder, name) = inside.split_once('/')?;
    let known = (FOLDERS.contains(&folder) && is_record_name(name)) || folder == ASSETS;
    (known && config.projects.contains_key(project)).then_some((project, inside))
}

fn project_files(root: &Path, config: &Config) -> Result<Files> {
    let mut files = Files::new();
    for id in config.projects.keys() {
        for folder in FOLDERS.iter().chain(&[ASSETS]) {
            walk(
                root,
                &format!("{}/{folder}", project_folder(id)),
                &mut files,
            )?;
        }
    }
    files.retain(|path, _| record_of(config, path).is_some());
    Ok(files)
}

fn shared_notes(folder: &Path) -> Result<Vec<(String, Doc)>> {
    let mut files = Files::new();
    for kind in ["notes", "decisions"] {
        walk(folder, kind, &mut files)?;
    }
    Ok(files
        .into_iter()
        .map(|(path, bytes)| {
            let doc = Doc::parse(&path, &bytes);
            (path, doc)
        })
        .filter(|(_, doc)| is_shared(doc))
        .collect())
}

/// What only goes out: the profile, the shared Personal notes, the names of
/// the chosen projects and the guide for cloud agents.
fn outgoing(home: &Path, config: &Config, vault: &Vault) -> Result<Files> {
    let mut files = Files::new();
    walk(home, PROFILE, &mut files)?;
    let personal = vault.folder(PERSONAL);
    for (path, _) in shared_notes(&personal)? {
        let bytes = fs::read(personal.join(&path))?;
        files.insert(format!("{}/{path}", project_folder(PERSONAL)), bytes);
    }
    for name in [MANIFEST, ".gitignore"] {
        if let Ok(bytes) = fs::read(home.join(name)) {
            files.insert(name.into(), bytes);
        }
    }
    let mut registry = BTreeMap::new();
    let mut projects = String::new();
    for project in vault.projects() {
        let code = config.projects.get(&project.id);
        if project.id != PERSONAL && code.is_none() {
            continue;
        }
        registry.insert(&project.id, project);
        if let Some(code) = code {
            let code = code
                .as_ref()
                .map_or(String::new(), |code| format!(", code in `{code}`"));
            projects.push_str(&format!("- `{}`: {}{code}\n", project.id, project.name));
        }
    }
    let mut registry = serde_json::to_vec_pretty(&registry)?;
    registry.push(b'\n');
    files.insert(REGISTRY.into(), registry);
    let guide = GUIDE
        .replace("{projects}", projects.trim_end())
        .replace("{instructions}", INSTRUCTIONS);
    files.insert("AGENTS.md".into(), guide.into());
    files.insert("CLAUDE.md".into(), "@AGENTS.md\n".into());
    Ok(files)
}

/// Whether this repository ever held `file`'s content at `path`.
fn had(root: &Path, path: &str, file: &Path) -> bool {
    let file = file.to_string_lossy();
    let Ok(blob) = git(root, &["hash-object", "--no-filters", "--", &file]) else {
        return false;
    };
    git(
        root,
        &[
            "--literal-pathspecs",
            "log",
            "-m",
            "--format=",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--",
            path,
        ],
    )
    .is_ok_and(|log| log.contains(blob.trim()))
}

fn put(root: &Path, path: &str, bytes: &[u8]) -> Result<()> {
    let target = root.join(path);
    let parent = target.parent().context("A record has a folder")?;
    fs::create_dir_all(parent)?;
    ensure!(
        parent.canonicalize()?.starts_with(root.canonicalize()?),
        "{path} leads outside {}",
        root.display()
    );
    write_atomic(&target, bytes)
}

/// Bring the checkout to the remote's state, with the branches that cloud
/// agents pushed merged in. Returns the branches that could not be merged.
fn refresh(root: &Path) -> Result<Vec<String>> {
    git(root, &["fetch", "-q", "--prune", "origin"]).context("Cannot reach the cloud memory")?;
    let branch = git(root, &["symbolic-ref", "--short", "HEAD"])?;
    let main = format!("refs/remotes/origin/{}", branch.trim());
    if git(root, &["rev-parse", "--verify", "-q", &main]).is_err() {
        ensure!(
            git(root, &["rev-parse", "--verify", "-q", "HEAD"]).is_err(),
            "The cloud memory's branch {} is gone from the remote",
            branch.trim()
        );
        return Ok(Vec::new());
    }
    git(root, &["reset", "-q", "--hard", &main])?;
    git(root, &["clean", "-fdq"])?;
    let open = git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--no-merged=HEAD",
            "refs/remotes/origin",
        ],
    )?;
    let mut left = Vec::new();
    for name in open.lines().filter(|name| !name.ends_with("/HEAD")) {
        let short = name.trim_start_matches("refs/remotes/origin/");
        let message = format!("Merge {short}");
        if git(root, &["merge", "-q", "--no-ff", "-m", &message, name]).is_err() {
            let _ = git(root, &["merge", "--abort"]);
            left.push(short.to_owned());
        }
    }
    Ok(left)
}

/// Why a record from the cloud cannot be taken. The bytes to store otherwise.
fn accept(inside: &str, bytes: &[u8], new: bool) -> Result<Vec<u8>, &'static str> {
    if inside.starts_with(ASSETS) {
        return match bytes.len() as u64 > MAX_ASSET {
            true => Err("larger than 8 MiB"),
            false => Ok(bytes.to_vec()),
        };
    }
    if !new || !inside.starts_with(HANDOFFS) {
        return Ok(bytes.to_vec());
    }
    let mut doc = Doc::parse(inside, bytes);
    if Handoff::from_doc("cloud", &doc).is_none() {
        return Err("a handoff without its required fields");
    }
    // Afterturn did not see that checkout, so nothing may claim it did.
    let observed: Vec<_> = doc
        .meta
        .keys()
        .filter(|key| key.as_str().is_some_and(|key| key.starts_with("git_")))
        .cloned()
        .collect();
    if observed.is_empty() {
        return Ok(bytes.to_vec());
    }
    for key in observed {
        doc.meta.remove(&key);
    }
    Ok(Doc::render(&doc.title, &doc.meta, &doc.body).into_bytes())
}

struct Machine {
    root: PathBuf,
    exchanged: Exchanged,
    exchanged_file: PathBuf,
    _lock: fs::File,
}

impl Machine {
    fn open(config: &Config) -> Result<Self> {
        let folder = machine_folder()?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join("lock"))?;
        lock.lock()?;
        let root = checkout(config)?;
        let exchanged_file = folder.join(format!("{}.json", key(config)));
        let exchanged = match fs::read(&exchanged_file) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("Cannot read {}", exchanged_file.display()))?,
            Err(_) => Exchanged::new(),
        };
        Ok(Self {
            root,
            exchanged,
            exchanged_file,
            _lock: lock,
        })
    }

    fn save(&self) -> Result<()> {
        write_atomic(&self.exchanged_file, &serde_json::to_vec(&self.exchanged)?)
    }
}

/// Publish what changed here and take what changed in the cloud. None when no
/// cloud memory is set up.
pub fn exchange(home: &Path, allow_secrets: bool) -> Result<Option<Report>> {
    let Some(config) = Config::load(home)? else {
        return Ok(None);
    };
    let mut machine = Machine::open(&config)?;
    let root = machine.root.clone();
    let vault = Vault::open(&home.join(VAULT_DIR))?;
    let mut report = Report::default();
    for branch in refresh(&root)? {
        report.refused.push(format!(
            "branch {branch}: it conflicts with the rest of the cloud memory"
        ));
    }

    let ours = project_files(home, &config)?;
    let theirs = project_files(&root, &config)?;
    let mut write: Vec<(&str, Option<&[u8]>)> = Vec::new();
    let mut conflicts = BTreeSet::new();
    let paths: BTreeSet<&String> = ours
        .keys()
        .chain(
            machine
                .exchanged
                .keys()
                .filter(|p| record_of(&config, p).is_some()),
        )
        .collect();
    for path in paths {
        let (here, there) = (ours.get(path), theirs.get(path));
        if here == there {
            continue;
        }
        let last = machine.exchanged.get(path);
        let (here_hash, there_hash) = (here.map(|b| hash(b)), there.map(|b| hash(b)));
        if last.is_some() && here_hash.as_ref() == last {
            continue; // Only the cloud changed it.
        }
        let ours = here.map(Vec::as_slice);
        if there.is_none() {
            // New or edited here. Deleted in the cloud alone, it stays in the home.
            if last.is_some() || !had(&root, path, &home.join(path)) {
                write.push((path, ours));
            }
        } else if there_hash.as_ref() == last {
            write.push((path, ours));
        } else if here.is_some() && had(&root, path, &home.join(path)) {
            continue; // The cloud built on this version.
        } else if there.is_some() && had(home, path, &root.join(path)) {
            write.push((path, ours)); // This home built on the cloud's version.
        } else {
            conflicts.insert(path.clone());
        }
    }

    let out = outgoing(home, &config, &vault)?;
    for (path, bytes) in &out {
        if fs::read(root.join(path)).ok().as_ref() != Some(bytes) {
            write.push((path, Some(bytes)));
        }
    }
    // Published before and not any more: a note taken back or a project left out.
    let withdrawn: Vec<String> = machine
        .exchanged
        .keys()
        .filter(|path| !out.contains_key(*path) && record_of(&config, path).is_none())
        .cloned()
        .collect();
    for path in &withdrawn {
        if root.join(path).is_file() {
            write.push((path, None));
        }
    }

    report.published = write.len();
    for (path, bytes) in write {
        match bytes {
            Some(bytes) => put(&root, path, bytes)?,
            None if root.join(path).is_file() => fs::remove_file(root.join(path))?,
            None => {}
        }
    }
    push(&root, allow_secrets)?;

    // The remote has it now, so what was sent counts as exchanged.
    for path in &withdrawn {
        machine.exchanged.remove(path);
    }
    for (path, bytes) in &out {
        machine.exchanged.insert(path.clone(), hash(bytes));
    }
    let theirs = project_files(&root, &config)?;
    for (path, bytes) in &ours {
        if theirs.get(path) == Some(bytes) {
            machine.exchanged.insert(path.clone(), hash(bytes));
        }
    }
    let gone: Vec<_> = machine
        .exchanged
        .keys()
        .filter(|p| {
            record_of(&config, p).is_some() && !ours.contains_key(*p) && !theirs.contains_key(*p)
        })
        .cloned()
        .collect();
    for path in gone {
        machine.exchanged.remove(&path);
    }

    for (path, bytes) in &theirs {
        let here = ours.get(path);
        if here == Some(bytes) || conflicts.contains(path) {
            continue;
        }
        let (_, inside) = record_of(&config, path).context("A record names its project")?;
        let stored = match accept(inside, bytes, here.is_none()) {
            Ok(stored) => stored,
            Err(reason) => {
                report.refused.push(format!("{path}: {reason}"));
                continue;
            }
        };
        // Saved in the meantime: compare again at the next sync.
        if fs::read(home.join(path)).ok().as_ref() != here {
            continue;
        }
        put(home, path, &stored)?;
        machine.exchanged.insert(path.clone(), hash(bytes));
        report.taken.push(path.clone());
    }
    let mut personal = Files::new();
    walk(&root, &project_folder(PERSONAL), &mut personal)?;
    for path in personal.keys().filter(|path| !out.contains_key(*path)) {
        report.refused.push(format!(
            "{path}: Personal notes are not taken from the cloud"
        ));
    }
    machine.save()?;
    report.conflicts = conflicts.into_iter().collect();
    Ok(Some(report))
}

fn push(root: &Path, allow_secrets: bool) -> Result<()> {
    git(root, &["add", "-A"])?;
    if !git(root, &["status", "--porcelain"])?.trim().is_empty() {
        if !allow_secrets {
            let found = staged_secrets(root)?;
            if !found.is_empty() {
                bail!(
                    "These notes look like they hold a password or token, so nothing went to the cloud memory. Remove them, or run afterturn sync --allow-secrets if they are harmless:\n{}",
                    listed(&found)
                );
            }
        }
        git(
            root,
            &["commit", "-q", "-m", "Update memory from Afterturn"],
        )?;
    }
    git(root, &["push", "-q", "-u", "origin", "HEAD"])
        .context("Cannot push to the cloud memory. The next sync tries again")?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Keep {
    /// The version in this home.
    Home,
    /// The version from the cloud.
    Cloud,
}

/// Settle a record that changed on both sides. The next sync carries it out.
pub fn resolve(home: &Path, path: &str, keep: Keep) -> Result<()> {
    let config = Config::require(home)?;
    ensure!(
        record_of(&config, path).is_some(),
        "Give the path as the sync printed it"
    );
    let mut machine = Machine::open(&config)?;
    refresh(&machine.root)?;
    let version = match keep {
        // The side that equals the last exchange is the one that gives way.
        Keep::Home => fs::read(machine.root.join(path)),
        Keep::Cloud => fs::read(home.join(path)),
    };
    match version {
        Ok(bytes) => machine.exchanged.insert(path.to_owned(), hash(&bytes)),
        // Deleted here and edited in the cloud: forget it, and it arrives as new.
        Err(_) if keep == Keep::Cloud && machine.root.join(path).is_file() => {
            machine.exchanged.remove(path)
        }
        Err(_) => bail!("{path} is missing on one side, so there is nothing to choose between"),
    };
    machine.save()
}

/// Create a private repository in the user's own GitHub account and return its URL.
pub fn create_private_repo(name: &str) -> Result<String> {
    let output = std::process::Command::new("gh")
        .args(["repo", "create", name, "--private"])
        .output()
        .context("Creating the repository needs the GitHub CLI (gh). Install it and run gh auth login, or create a private repository yourself and pass its URL")?;
    ensure!(
        output.status.success(),
        "GitHub did not create {name}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .find(|word| word.starts_with("https://"))
        .map(str::to_owned)
        .with_context(|| {
            format!("{name} was created, but gh did not print its URL. Pass it yourself")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            url: "git@github.com:me/brain-cloud.git".into(),
            projects: [("demo".to_owned(), None)].into(),
        }
    }

    #[test]
    fn only_records_of_chosen_projects_travel_both_ways() {
        let config = config();
        let yes = |path| record_of(&config, path).is_some();
        assert!(yes("vault/projects/demo/notes/a.md"));
        assert!(yes("vault/projects/demo/assets/x/a.png"));
        for path in [
            "vault/projects/other/notes/a.md",
            "vault/projects/personal/notes/a.md",
            "vault/projects/demo/learned/a.md",
            "vault/projects/demo/notes/deep/a.md",
            "vault/projects/demo/notes/a.sh",
            "profile/skills/x/SKILL.md",
            "afterturn.toml",
        ] {
            assert!(!yes(path), "{path}");
        }
        assert_eq!(config.name(), "brain-cloud");
    }

    #[test]
    fn a_cloud_handoff_cannot_claim_what_afterturn_observed() {
        let text = "---\ntitle: H\nagent: Codex\nrecorded_at: '2026-12-24T10:00:00Z'\ngoal: g\nchanges: c\nnext_step: n\ngit_commit: abc\n---\n\nx\n";
        let taken = accept("handoffs/a.md", text.as_bytes(), true).unwrap();
        let taken = String::from_utf8(taken).unwrap();
        assert!(!taken.contains("git_commit") && taken.contains("agent: Codex"));
        assert!(accept("handoffs/a.md", b"no fields", true).is_err());
        assert!(accept("notes/a.md", b"no fields", true).is_ok());
    }
}
