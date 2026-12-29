//! Carry chosen context to another computer in one file: whole projects,
//! single notes and decisions, or skills. For homes that do not share a
//! repository, or where only a part should go along.

use crate::{
    artifacts,
    home::{Home, write_atomic},
    memory::{Doc, FOLDERS, Store, is_record_name},
    records::SHARED,
    secrets, skill,
    sync::listed,
    vault::{PERSONAL, Vault},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
};

const MANIFEST: &str = "afterturn-pack.json";
const VERSION: u32 = 1;
const PROJECTS: &str = "projects";
const SKILLS: &str = "skills";
const ASSETS: &str = "assets";
const MAX_FILE: u64 = 64 * 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
struct Manifest {
    version: u32,
    /// Names of the projects that the records belong to.
    projects: BTreeMap<String, String>,
}

#[derive(Debug, Default)]
pub struct Choice {
    pub projects: Vec<String>,
    /// `project/decisions/file.md`, or a title.
    pub records: Vec<String>,
    pub skills: Vec<String>,
}

struct Entry {
    bytes: Vec<u8>,
    executable: bool,
}

type Entries = BTreeMap<String, Entry>;

/// Regular files below `folder`, named from `prefix`. Hidden files and links are left out.
fn collect(folder: &Path, prefix: &str, out: &mut Entries) -> Result<()> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
            continue;
        };
        let path = format!("{prefix}/{name}");
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect(&entry.path(), &path, out)?;
        } else if meta.is_file() {
            let entry = Entry {
                bytes: fs::read(entry.path())?,
                executable: is_executable(&meta),
            };
            out.insert(path, entry);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode();
    fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o111))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// The note or decision that a path or title names.
fn find(vault: &Vault, store: &Store, wanted: &str) -> Result<(String, String)> {
    if let Some((project, path)) = wanted.split_once('/')
        && vault.project(project).is_some()
        && store.read(project, path).is_ok()
    {
        return Ok((project.to_owned(), path.to_owned()));
    }
    let title = wanted.trim().to_lowercase();
    let mut found = Vec::new();
    for project in vault.projects() {
        for folder in ["notes", "decisions"] {
            for doc in store.list(&project.id, folder)? {
                if doc.title.to_lowercase() == title {
                    found.push((project.id.clone(), doc.path.clone()));
                }
            }
        }
    }
    match found.len() {
        0 => bail!(
            "No note or decision is titled \"{wanted}\". Give its full title, or its path such as billing/decisions/<file>.md"
        ),
        1 => Ok(found.remove(0)),
        _ => {
            let paths: Vec<_> = found
                .iter()
                .map(|(p, path)| format!("{p}/{path}"))
                .collect();
            bail!(
                "Several records are titled \"{wanted}\". Give the path of one:\n{}",
                listed(&paths)
            )
        }
    }
}

/// A record with what it needs to be understood: its replacement, the notes a
/// skill refers to, the files that belong to it and the attachments it shows.
fn with_context(
    vault: &Vault,
    store: &Store,
    project: &str,
    path: &str,
    out: &mut Entries,
) -> Result<()> {
    let folder = vault.folder(project);
    let mut assets = Entries::new();
    collect(&folder.join(ASSETS), ASSETS, &mut assets)?;
    let cards = store.list(project, artifacts::FOLDER)?;
    let mut next = vec![path.to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(path) = next.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(doc) = store.read(project, &path) else {
            continue; // A link to a record that is gone does not stop the rest.
        };
        next.extend(doc.text("superseded_by").map(str::to_owned));
        next.extend(doc.list("references"));
        for card in &cards {
            if card.list("records").contains(&path) {
                next.push(card.path.clone());
            }
        }
        let copy = doc.text("vault_copy").unwrap_or_default();
        for (name, asset) in &assets {
            // Without the extension, so that a drawing brings its preview.
            let stem = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(stem, _)| stem);
            let shown = doc.body.contains(stem) || doc.body.contains(&stem.replace(' ', "%20"));
            if shown || name == copy {
                out.insert(
                    format!("{PROJECTS}/{project}/{name}"),
                    Entry {
                        bytes: asset.bytes.clone(),
                        executable: false,
                    },
                );
            }
        }
        out.insert(
            format!("{PROJECTS}/{project}/{path}"),
            Entry {
                bytes: fs::read(folder.join(&path))?,
                executable: false,
            },
        );
    }
    Ok(())
}

/// Write the chosen context to `out`. Returns the packed paths.
pub fn pack(home: &Home, choice: &Choice, out: &Path, allow_secrets: bool) -> Result<Vec<String>> {
    ensure!(
        !(choice.projects.is_empty() && choice.records.is_empty() && choice.skills.is_empty()),
        "Choose what to pack with --project, --record or --skill"
    );
    let vault = Vault::open(&home.vault())?;
    let store = Store::open(
        vault
            .projects()
            .map(|p| (p.id.clone(), vault.folder(&p.id))),
    )?;
    let mut entries = Entries::new();
    let mut projects = BTreeMap::new();
    let mut include = |id: &str| {
        let project = vault
            .project(id)
            .with_context(|| format!("Unknown project {id}"))?;
        projects.insert(id.to_owned(), project.name.clone());
        Ok::<_, anyhow::Error>(())
    };
    for id in &choice.projects {
        include(id)?;
        for folder in FOLDERS.iter().chain(&[ASSETS]) {
            collect(
                &vault.folder(id).join(folder),
                &format!("{PROJECTS}/{id}/{folder}"),
                &mut entries,
            )?;
        }
    }
    for wanted in &choice.records {
        let (project, path) = find(&vault, &store, wanted)?;
        include(&project)?;
        with_context(&vault, &store, &project, &path, &mut entries)?;
    }
    for name in &choice.skills {
        skill::valid_name(name)?;
        let folder = home.skills().join(name);
        ensure!(
            folder.join("SKILL.md").is_file(),
            "No skill named {name} in the library"
        );
        collect(&folder, &format!("{SKILLS}/{name}"), &mut entries)?;
    }
    entries.retain(|path, _| allowed(path));

    if !allow_secrets {
        let mut found = Vec::new();
        for (path, entry) in &entries {
            if let Ok(text) = std::str::from_utf8(&entry.bytes) {
                for (line, kind) in secrets::lines(text) {
                    found.push(format!("{path}:{line} ({kind})"));
                }
            }
        }
        ensure!(
            found.is_empty(),
            "These look like they hold a password or token, so nothing was packed. Remove them, or add --allow-secrets if they are harmless:\n{}",
            listed(&found)
        );
    }

    let manifest = Manifest {
        version: VERSION,
        projects,
    };
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file(MANIFEST, options)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
    for (path, entry) in &entries {
        let mode = if entry.executable { 0o755 } else { 0o644 };
        zip.start_file(path.as_str(), options.unix_permissions(mode))?;
        zip.write_all(&entry.bytes)?;
    }
    let bytes = zip.finish()?.into_inner();
    write_atomic(out, &bytes)?;
    Ok(entries.into_keys().collect())
}

/// Whether a pack may hold this path. Checked on both ends.
fn allowed(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    let plain = parts.iter().all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.contains(['\\', ':'])
            && !part.chars().any(char::is_control)
    });
    plain
        && match parts.as_slice() {
            [PROJECTS, _, ASSETS, _, ..] => true,
            [PROJECTS, _, folder, name] => FOLDERS.contains(folder) && is_record_name(name),
            [SKILLS, name, _, ..] => skill::valid_name(name).is_ok(),
            _ => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Add,
    Same,
    /// Another version is here. It stays unless replacing was asked for.
    Differs,
}

pub struct Step {
    pub path: String,
    pub action: Action,
}

/// Compare a pack with this home and, with `apply`, take it over. What is here
/// already is only changed with `replace`.
pub fn unpack(home: &Home, file: &Path, apply: bool, replace: bool) -> Result<Vec<Step>> {
    let reader = fs::File::open(file).with_context(|| format!("Cannot read {}", file.display()))?;
    let mut zip = zip::ZipArchive::new(reader).context("This is not an Afterturn pack")?;
    let manifest: Manifest = {
        let entry = zip
            .by_name(MANIFEST)
            .context("This is not an Afterturn pack")?;
        serde_json::from_reader(entry.take(MAX_FILE))?
    };
    ensure!(
        manifest.version == VERSION,
        "This pack was made by another version of Afterturn. Update Afterturn here."
    );
    let mut entries = Entries::new();
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        let path = entry.name().to_owned();
        if path == MANIFEST {
            continue;
        }
        ensure!(
            entry.is_file() && allowed(&path),
            "The pack holds an unexpected file, {path}. Nothing was changed."
        );
        let executable = entry.unix_mode().is_some_and(|mode| mode & 0o100 != 0);
        let mut bytes = Vec::new();
        entry.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE,
            "{path} is larger than 64 MiB"
        );
        if path.starts_with(&format!("{PROJECTS}/{PERSONAL}/")) {
            bytes = not_shared(&path, bytes);
        }
        entries.insert(path, Entry { bytes, executable });
    }

    let mut vault = Vault::open(&home.vault())?;
    for path in entries.keys() {
        let project = path
            .strip_prefix("projects/")
            .and_then(|rest| rest.split('/').next());
        if let Some(id) = project {
            ensure!(
                vault.project(id).is_some() || manifest.projects.contains_key(id),
                "The pack does not name its project {id}"
            );
        }
    }
    let target = |path: &str| match path.strip_prefix("skills/") {
        Some(rest) => home.skills().join(rest),
        None => home.vault().join(path),
    };
    let mut steps = Vec::new();
    for (path, entry) in &entries {
        let action = match fs::read(target(path)) {
            Ok(bytes) if same(path, &bytes, &entry.bytes) => Action::Same,
            Ok(_) => Action::Differs,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Action::Add,
            Err(error) => return Err(error).with_context(|| format!("Cannot read {path}")),
        };
        steps.push(Step {
            path: path.clone(),
            action,
        });
    }
    // Files of one skill belong together, so half of another version is not added.
    let skill_of = |path: &str| {
        let name = path.strip_prefix("skills/")?.split('/').next()?;
        Some(name.to_owned())
    };
    let mixed: BTreeSet<_> = steps
        .iter()
        .filter(|step| step.action == Action::Differs)
        .filter_map(|step| skill_of(&step.path))
        .collect();
    for step in &mut steps {
        if step.action == Action::Add && skill_of(&step.path).is_some_and(|s| mixed.contains(&s)) {
            step.action = Action::Differs;
        }
    }
    if !apply {
        return Ok(steps);
    }

    for (id, name) in &manifest.projects {
        if vault.project(id).is_none() {
            vault.add_project(id, name, None)?;
        }
    }
    let root = home.root().canonicalize()?;
    for step in &steps {
        if step.action == Action::Same || (step.action == Action::Differs && !replace) {
            continue;
        }
        let entry = &entries[&step.path];
        let target = target(&step.path);
        let parent = target.parent().context("A packed file has a folder")?;
        fs::create_dir_all(parent)?;
        ensure!(
            parent.canonicalize()?.starts_with(&root),
            "{} leads outside the home",
            step.path
        );
        write_atomic(&target, &entry.bytes)?;
        if entry.executable {
            make_executable(&target)?;
        }
    }
    Ok(steps)
}

/// Whether a Personal note reaches every session is decided on each home, so
/// that switch alone does not make a note differ either.
fn same(path: &str, here: &[u8], packed: &[u8]) -> bool {
    here == packed
        || (path.starts_with(&format!("{PROJECTS}/{PERSONAL}/"))
            && not_shared(path, here.to_vec()) == packed)
}

fn not_shared(path: &str, bytes: Vec<u8>) -> Vec<u8> {
    let mut doc = Doc::parse(path, &bytes);
    match doc.meta.remove(SHARED) {
        Some(_) => Doc::render(&doc.title, &doc.meta, &doc.body).into_bytes(),
        None => bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_holds_only_records_attachments_and_skills() {
        for path in [
            "projects/demo/notes/a.md",
            "projects/demo/assets/x/a.png",
            "skills/review/SKILL.md",
            "skills/review/scripts/run.sh",
        ] {
            assert!(allowed(path), "{path}");
        }
        for path in [
            "projects/demo/notes/../../x.md",
            "projects/demo/notes/a.sh",
            "projects/demo/other/a.md",
            "projects/demo/assets/.git/config",
            "skills/../afterturn.toml",
            "skills/a\\..\\b/SKILL.md",
            "/projects/demo/notes/a.md",
            "afterturn.toml",
        ] {
            assert!(!allowed(path), "{path}");
        }
    }
}
