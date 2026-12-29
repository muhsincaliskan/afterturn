//! Put the home's skills and instructions where each agent reads them.

use crate::home::{Home, MachineConfig, expand};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub struct Options {
    pub dry_run: bool,
    /// Move an existing file that Afterturn does not manage aside instead of skipping it.
    pub replace: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    Linked,
    Copied,
    Refreshed,
    Replaced(PathBuf),
    Skipped(&'static str),
    Removed,
}

/// Copies made where symlinks are unavailable (Windows without Developer Mode).
#[derive(Default, Deserialize, Serialize)]
struct CopyState {
    targets: BTreeSet<PathBuf>,
}

impl CopyState {
    fn path() -> Result<PathBuf> {
        Ok(MachineConfig::dir()?.join("copied-links.json"))
    }

    fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.is_file() {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    fn save(&self) -> Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().expect("config file has a folder"))?;
        crate::home::write_atomic(&path, &serde_json::to_vec_pretty(self)?)
    }
}

pub struct Step {
    pub agent: String,
    pub target: PathBuf,
    pub outcome: Outcome,
}

/// Link every skill and the shared instructions into the selected agents.
pub fn link(home: &Home, only: Option<&str>, options: Options) -> Result<Vec<Step>> {
    let skills = list_skills(&home.skills())?;
    let mut copies = CopyState::load()?;
    let mut steps = Vec::new();
    let mut known = false;
    for agent in &home.manifest.agents {
        if only.is_some_and(|name| name != agent.name) {
            continue;
        }
        known = true;
        if !agent.enabled && only.is_none() {
            continue;
        }
        let mut record = |target: PathBuf, outcome: Outcome| {
            steps.push(Step {
                agent: agent.name.clone(),
                target,
                outcome,
            })
        };
        if let Some(raw) = &agent.skills {
            let folder = expand(raw)?;
            for name in &skills {
                let target = folder.join(name);
                let outcome = place(
                    &home.skills().join(name),
                    &target,
                    true,
                    &mut copies,
                    options,
                )?;
                record(target, outcome);
            }
            for target in prune(home, &folder, &skills, &mut copies, options)? {
                record(target, Outcome::Removed);
            }
        }
        if let Some(raw) = &agent.instructions {
            let target = expand(raw)?;
            let outcome = place(&home.instructions(), &target, false, &mut copies, options)?;
            record(target, outcome);
        }
    }
    if let Some(name) = only {
        ensure!(known, "No agent named {name} in afterturn.toml");
    }
    if !options.dry_run {
        copies.save()?;
    }
    Ok(steps)
}

/// Bring the skills up to date in every agent that already has one from this
/// home, so a new skill needs no second command on any computer. An agent
/// that was never linked stays untouched, and so do the instructions.
pub fn refresh_skills(home: &Home) -> Result<Vec<Step>> {
    let skills = list_skills(&home.skills())?;
    let mut copies = CopyState::load()?;
    let options = Options {
        dry_run: false,
        replace: false,
    };
    let mut steps = Vec::new();
    for agent in home.manifest.agents.iter().filter(|agent| agent.enabled) {
        let Some(raw) = &agent.skills else { continue };
        let folder = expand(raw)?;
        if !has_ours(home, &folder, &copies) {
            continue;
        }
        let mut record = |target: PathBuf, outcome: Outcome| {
            if outcome != Outcome::Unchanged {
                steps.push(Step {
                    agent: agent.name.clone(),
                    target,
                    outcome,
                });
            }
        };
        for name in &skills {
            let target = folder.join(name);
            let source = home.skills().join(name);
            let outcome = place(&source, &target, true, &mut copies, options)?;
            record(target, outcome);
        }
        for target in prune(home, &folder, &skills, &mut copies, options)? {
            record(target, Outcome::Removed);
        }
    }
    if !steps.is_empty() {
        copies.save()?;
    }
    Ok(steps)
}

fn has_ours(home: &Home, folder: &Path, copies: &CopyState) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).any(|path| {
        fs::read_link(&path).is_ok_and(|to| to.starts_with(home.skills()))
            || copies.targets.contains(&path)
    })
}

/// Skill folders in the home: each has a SKILL.md.
pub fn list_skills(root: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    if !root.is_dir() {
        return Ok(names);
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_dir()
            && !name.starts_with('.')
            && entry.path().join("SKILL.md").is_file()
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn place(
    source: &Path,
    target: &Path,
    dir: bool,
    copies: &mut CopyState,
    options: Options,
) -> Result<Outcome> {
    let managed_copy = copies.targets.contains(target);
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if fs::read_link(target)? == source {
                return Ok(Outcome::Unchanged);
            }
            if !options.replace {
                return Ok(Outcome::Skipped("links elsewhere; rerun with --replace"));
            }
            let aside = set_aside(target, options)?;
            create(source, target, dir, copies, options)?;
            Ok(Outcome::Replaced(aside))
        }
        Ok(_) if managed_copy => {
            if same_contents(source, target)? {
                return Ok(Outcome::Unchanged);
            }
            if !options.dry_run {
                remove(target)?;
                copy(source, target)?;
            }
            Ok(Outcome::Refreshed)
        }
        Ok(_) => {
            if !options.replace {
                return Ok(Outcome::Skipped(
                    "exists and is not managed by Afterturn; rerun with --replace to move it aside",
                ));
            }
            let aside = set_aside(target, options)?;
            create(source, target, dir, copies, options)?;
            Ok(Outcome::Replaced(aside))
        }
        Err(_) => create(source, target, dir, copies, options),
    }
}

fn create(
    source: &Path,
    target: &Path,
    dir: bool,
    copies: &mut CopyState,
    options: Options,
) -> Result<Outcome> {
    if options.dry_run {
        return Ok(Outcome::Linked);
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Cannot create {}", parent.display()))?;
    }
    match symlink(source, target, dir) {
        Ok(()) => {
            copies.targets.remove(target);
            Ok(Outcome::Linked)
        }
        Err(error) if cfg!(windows) => {
            tracing::debug!("symlink failed, copying instead: {error}");
            copy(source, target)?;
            copies.targets.insert(target.to_owned());
            Ok(Outcome::Copied)
        }
        Err(error) => Err(error).with_context(|| format!("Cannot link {}", target.display())),
    }
}

/// Remove links to skills that are no longer in the home.
fn prune(
    home: &Home,
    folder: &Path,
    skills: &[String],
    copies: &mut CopyState,
    options: Options,
) -> Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(removed);
    };
    for entry in entries {
        let target = entry?.path();
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        if skills.iter().any(|s| *s == name) {
            continue;
        }
        let ours = match fs::read_link(&target) {
            Ok(dest) => dest.starts_with(home.skills()),
            Err(_) => copies.targets.contains(&target),
        };
        if ours {
            if !options.dry_run {
                remove(&target)?;
                copies.targets.remove(&target);
            }
            removed.push(target);
        }
    }
    Ok(removed)
}

fn set_aside(target: &Path, options: Options) -> Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".before-afterturn-{stamp}"));
    let aside = target.with_file_name(name);
    if !options.dry_run {
        fs::rename(target, &aside)
            .with_context(|| format!("Cannot move {} aside", target.display()))?;
    }
    Ok(aside)
}

#[cfg(unix)]
fn symlink(source: &Path, target: &Path, _dir: bool) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, target)
}

#[cfg(windows)]
fn symlink(source: &Path, target: &Path, dir: bool) -> std::io::Result<()> {
    if dir {
        std::os::windows::fs::symlink_dir(source, target)
    } else {
        std::os::windows::fs::symlink_file(source, target)
    }
}

fn remove(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)?;
    } else if meta.file_type().is_symlink()
        && cfg!(windows)
        && fs::metadata(path).is_ok_and(|m| m.is_dir())
    {
        fs::remove_dir(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn copy(source: &Path, target: &Path) -> Result<()> {
    if source.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        fs::copy(source, target)?;
    }
    Ok(())
}

fn same_contents(a: &Path, b: &Path) -> Result<bool> {
    if a.is_dir() != b.is_dir() {
        return Ok(false);
    }
    if !a.is_dir() {
        return Ok(fs::read(a)? == fs::read(b)?);
    }
    let names = |p: &Path| -> Result<BTreeSet<_>> {
        Ok(fs::read_dir(p)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect())
    };
    let left = names(a)?;
    if left != names(b)? {
        return Ok(false);
    }
    for name in left {
        if !same_contents(&a.join(&name), &b.join(&name))? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fixture() -> Result<(tempfile::TempDir, (), Home)> {
        static CONFIG: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let config = CONFIG.get_or_init(|| tempfile::tempdir().expect("temporary folder"));
        // SAFETY: set once, before any test in this binary reads it.
        unsafe { std::env::set_var("AFTERTURN_CONFIG_DIR", config.path()) };
        let dir = tempfile::tempdir()?;
        let agents = dir.path().join("agents");
        let root = dir.path().join("home");
        fs::create_dir_all(root.join("profile/skills/review"))?;
        fs::create_dir_all(root.join("profile/instructions"))?;
        fs::write(
            root.join("profile/skills/review/SKILL.md"),
            "---\nname: review\n---\n",
        )?;
        fs::write(root.join("profile/skills/review/checklist.md"), "- check\n")?;
        fs::write(root.join("profile/instructions/AGENTS.md"), "# Shared\n")?;
        fs::write(
            root.join("afterturn.toml"),
            format!(
                "[[agents]]\nname = \"one\"\nskills = \"{0}/one/skills\"\ninstructions = \"{0}/one/AGENTS.md\"\n",
                agents.display()
            ),
        )?;
        let home = Home::open(&root)?;
        Ok((dir, (), home))
    }

    const LINK: Options = Options {
        dry_run: false,
        replace: false,
    };

    #[test]
    fn links_are_idempotent_and_existing_files_are_kept() -> Result<()> {
        let (dir, _config, home) = fixture()?;
        let agent = dir.path().join("agents/one");
        fs::create_dir_all(&agent)?;
        fs::write(agent.join("AGENTS.md"), "mine\n")?;

        let first = link(&home, None, LINK)?;
        assert_eq!(first[0].outcome, Outcome::Linked);
        assert!(matches!(first[1].outcome, Outcome::Skipped(_)));
        assert_eq!(fs::read_to_string(agent.join("AGENTS.md"))?, "mine\n");
        assert_eq!(
            fs::read_to_string(agent.join("skills/review/checklist.md"))?,
            "- check\n"
        );

        let again = link(&home, None, LINK)?;
        assert_eq!(again[0].outcome, Outcome::Unchanged);

        let replaced = link(
            &home,
            None,
            Options {
                replace: true,
                ..LINK
            },
        )?;
        let Outcome::Replaced(aside) = &replaced[1].outcome else {
            panic!("expected the file to be moved aside");
        };
        assert_eq!(fs::read_to_string(aside)?, "mine\n");
        assert_eq!(fs::read_to_string(agent.join("AGENTS.md"))?, "# Shared\n");
        Ok(())
    }

    #[test]
    fn removed_skills_are_unlinked_but_foreign_ones_stay() -> Result<()> {
        let (dir, _config, home) = fixture()?;
        let skills = dir.path().join("agents/one/skills");
        fs::create_dir_all(skills.join("someone-elses"))?;
        link(&home, None, LINK)?;
        fs::remove_dir_all(home.skills().join("review"))?;
        let steps = link(&home, None, LINK)?;
        assert!(steps.iter().any(|s| s.outcome == Outcome::Removed));
        assert!(fs::symlink_metadata(skills.join("review")).is_err());
        assert!(skills.join("someone-elses").is_dir());
        Ok(())
    }

    #[test]
    fn dry_run_changes_nothing() -> Result<()> {
        let (dir, _config, home) = fixture()?;
        let steps = link(
            &home,
            None,
            Options {
                dry_run: true,
                replace: false,
            },
        )?;
        assert_eq!(steps.len(), 2);
        assert!(!dir.path().join("agents").exists());
        Ok(())
    }
}
