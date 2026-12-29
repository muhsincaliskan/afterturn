//! Afterturn's memory layer.
//!
//! - [`doc`]: the record format, Markdown with flat YAML frontmatter.
//! - [`Store`]: reads and writes records in each project folder, checks
//!   revisions, and keeps a search index current as files change.
//! - [`index`]: the [`SearchIndex`] seam and the built-in full-text index.
//! - [`import`]: bring a Basic Memory project folder into an Afterturn project.
//! - [`legacy`]: one-time conversion of notes from the Basic Memory era.
//!
//! The Markdown files are the source of truth. Indexes live in memory and are
//! rebuilt from the files when the service starts, so nothing derived is ever
//! synced between computers. Edits made in an editor, or pulled by
//! `afterturn sync`, are picked up without a restart.

pub mod doc;
pub mod import;
pub mod index;
pub mod legacy;

pub use doc::Doc;
pub use index::{SearchIndex, TextIndex};

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};

/// The record folders inside a project. The folder decides what a record is.
pub const FOLDERS: [&str; 6] = [
    "notes",
    "decisions",
    "handoffs",
    "tools",
    "learned",
    "artifacts",
];
/// How long a scan of the files stays fresh before a read checks the disk again.
const RESCAN_AFTER: Duration = Duration::from_millis(750);
const SEARCH_LIMIT: usize = 40;

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    Missing(String),
    Conflict,
    Unavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) | Self::Missing(message) => f.write_str(message),
            Self::Conflict => f.write_str("This note changed. Read the latest revision and retry."),
            Self::Unavailable => f.write_str(
                "Afterturn could not read or write the vault. Check the vault folder and retry.",
            ),
        }
    }
}
impl std::error::Error for Error {}
pub type Outcome<T> = std::result::Result<T, Error>;

pub fn missing() -> Error {
    Error::Missing("Record was not found in this project.".into())
}

fn io_failed(error: impl std::fmt::Display) -> Error {
    tracing::warn!("vault storage error: {error}");
    Error::Unavailable
}

type Stamp = (SystemTime, u64);

struct State {
    index: Box<dyn SearchIndex>,
    docs: HashMap<String, HashMap<String, (Stamp, Arc<Doc>)>>,
    scanned: Option<Instant>,
}

/// One search result.
pub struct Found {
    pub project: String,
    pub doc: Arc<Doc>,
    pub excerpt: String,
}

pub struct Store {
    /// Project ID to its folder.
    projects: HashMap<String, PathBuf>,
    state: Mutex<State>,
}

impl Store {
    /// Open the projects with the built-in full-text index. Notes in the
    /// Basic Memory format are converted first.
    pub fn open(projects: impl IntoIterator<Item = (String, PathBuf)>) -> anyhow::Result<Self> {
        Self::with_index(projects, Box::new(TextIndex::new()?))
    }

    pub fn with_index(
        projects: impl IntoIterator<Item = (String, PathBuf)>,
        index: Box<dyn SearchIndex>,
    ) -> anyhow::Result<Self> {
        let projects: HashMap<_, _> = projects.into_iter().collect();
        let store = Self {
            state: Mutex::new(State {
                index,
                docs: projects
                    .keys()
                    .map(|id| (id.clone(), HashMap::new()))
                    .collect(),
                scanned: None,
            }),
            projects,
        };
        store.refresh(true)?;
        Ok(store)
    }

    /// Read one record straight from disk.
    pub fn read(&self, project: &str, path: &str) -> Outcome<Doc> {
        let file = self.file(project, path)?;
        match fs::read(&file) {
            Ok(bytes) => Ok(Doc::parse(path, &bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(missing()),
            Err(error) => Err(io_failed(error)),
        }
    }

    /// All records in one folder of a project, in no particular order.
    pub fn list(&self, project: &str, folder: &str) -> Outcome<Vec<Arc<Doc>>> {
        self.root(project)?;
        self.refresh(false)?;
        let state = self.lock();
        Ok(state.docs[project]
            .values()
            .filter(|(_, doc)| doc.folder() == folder)
            .map(|(_, doc)| doc.clone())
            .collect())
    }

    /// Search records in the given folders, best match first, each with an excerpt.
    pub fn search(&self, projects: &[&str], query: &str, folders: &[&str]) -> Outcome<Vec<Found>> {
        for project in projects {
            self.root(project)?;
        }
        self.refresh(false)?;
        let mut state = self.lock();
        let hits = state.index.search(projects, query, folders, SEARCH_LIMIT)?;
        Ok(hits
            .into_iter()
            .filter_map(|hit| {
                let (_, doc) = state.docs[&hit.project].get(&hit.path)?;
                Some(Found {
                    doc: doc.clone(),
                    project: hit.project,
                    excerpt: hit.excerpt,
                })
            })
            .collect())
    }

    /// Write a record. Without `expected`, the file must not exist yet. With it,
    /// the file must still have that revision.
    pub fn write(
        &self,
        project: &str,
        path: &str,
        title: &str,
        meta: &serde_yaml::Mapping,
        body: &str,
        expected: Option<&str>,
    ) -> Outcome<Doc> {
        let file = self.file(project, path)?;
        let dir = file.parent().expect("record path has a folder");
        // Holding the lock means two writers cannot both pass the revision check.
        let mut state = self.lock();
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(Error::Invalid(
                    "The record folder is not a directory.".into(),
                ));
            }
            Err(_) => fs::create_dir_all(dir).map_err(io_failed)?,
        }
        let current = match fs::read(&file) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_failed(error)),
        };
        match (expected, &current) {
            (None, Some(_)) => return Err(Error::Conflict),
            (Some(_), None) => return Err(missing()),
            (Some(expected), Some(bytes)) if doc::revision(bytes) != expected => {
                return Err(Error::Conflict);
            }
            _ => {}
        }
        let content = Doc::render(title, meta, body);
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io_failed)?;
        tmp.write_all(content.as_bytes()).map_err(io_failed)?;
        tmp.as_file().sync_all().map_err(io_failed)?;
        if expected.is_none() {
            tmp.persist_noclobber(&file).map_err(|_| Error::Conflict)?;
        } else {
            tmp.persist(&file).map_err(io_failed)?;
        }
        let doc = Doc::parse(path, content.as_bytes());
        let stamp = stamp(&fs::metadata(&file).map_err(io_failed)?);
        state.put(project, doc.clone(), stamp)?;
        Ok(doc)
    }

    fn root(&self, project: &str) -> Outcome<&Path> {
        self.projects
            .get(project)
            .map(PathBuf::as_path)
            .ok_or_else(|| Error::Missing("Unknown Afterturn project.".into()))
    }

    fn file(&self, project: &str, path: &str) -> Outcome<PathBuf> {
        let root = self.root(project)?;
        let invalid = || Error::Invalid("Use a project-relative Markdown record path.".into());
        let (folder, name) = path.split_once('/').ok_or_else(invalid)?;
        if !FOLDERS.contains(&folder) || !is_record_name(name) {
            return Err(invalid());
        }
        Ok(root.join(folder).join(name))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Bring the cache and index up to date with the files. Only changed files are read.
    fn refresh(&self, force: bool) -> Outcome<()> {
        let mut state = self.lock();
        if !force && state.scanned.is_some_and(|at| at.elapsed() < RESCAN_AFTER) {
            return Ok(());
        }
        for (project, root) in &self.projects {
            let mut seen = HashSet::new();
            for folder in FOLDERS {
                let Ok(entries) = fs::read_dir(root.join(folder)) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(name) = name.to_str().filter(|name| is_record_name(name)) else {
                        continue;
                    };
                    let Ok(meta) = entry.metadata() else { continue };
                    if !meta.is_file() {
                        continue;
                    }
                    let path = format!("{folder}/{name}");
                    let stamp = stamp(&meta);
                    seen.insert(path.clone());
                    if state.docs[project]
                        .get(&path)
                        .is_some_and(|(cached, _)| *cached == stamp)
                    {
                        continue;
                    }
                    // A note from a computer still on the Basic Memory format.
                    let stamp = match legacy::migrate_file(&entry.path(), folder) {
                        Ok(true) => {
                            tracing::info!(
                                project,
                                path,
                                "converted a note to the Afterturn format"
                            );
                            match fs::metadata(entry.path()) {
                                Ok(meta) => self::stamp(&meta),
                                Err(_) => continue,
                            }
                        }
                        Ok(false) => stamp,
                        Err(error) => {
                            tracing::warn!(path, "cannot convert legacy record: {error:#}");
                            stamp
                        }
                    };
                    match fs::read(entry.path()) {
                        Ok(bytes) => state.put(project, Doc::parse(&path, &bytes), stamp)?,
                        Err(error) => tracing::warn!(path, "cannot read record: {error}"),
                    }
                }
            }
            let gone: Vec<String> = state.docs[project]
                .keys()
                .filter(|path| !seen.contains(*path))
                .cloned()
                .collect();
            for path in gone {
                state.remove(project, &path)?;
            }
        }
        state.scanned = Some(Instant::now());
        Ok(())
    }
}

impl State {
    fn put(&mut self, project: &str, doc: Doc, stamp: Stamp) -> Outcome<()> {
        self.index.put(project, &doc)?;
        self.docs
            .entry(project.to_owned())
            .or_default()
            .insert(doc.path.clone(), (stamp, Arc::new(doc)));
        Ok(())
    }

    fn remove(&mut self, project: &str, path: &str) -> Outcome<()> {
        self.index.remove(project, path)?;
        if let Some(docs) = self.docs.get_mut(project) {
            docs.remove(path);
        }
        Ok(())
    }
}

fn stamp(meta: &fs::Metadata) -> Stamp {
    (
        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        meta.len(),
    )
}

pub(crate) fn is_record_name(name: &str) -> bool {
    name.ends_with(".md")
        && name.len() > 3
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_yaml::Mapping;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let demo = dir.path().join("demo");
        let other = dir.path().join("other");
        fs::create_dir_all(&demo).unwrap();
        fs::create_dir_all(&other).unwrap();
        let store = Store::open([("demo".into(), demo), ("other".into(), other)]).unwrap();
        (dir, store)
    }

    #[test]
    fn create_never_overwrites_and_updates_need_the_current_revision() {
        let (_dir, store) = store();
        let none = Mapping::new();
        let first = store
            .write("demo", "notes/a.md", "A", &none, "one", None)
            .unwrap();
        assert_eq!(store.read("demo", "notes/a.md").unwrap(), first);
        assert!(matches!(
            store.write("demo", "notes/a.md", "A", &none, "again", None),
            Err(Error::Conflict)
        ));
        let second = store
            .write(
                "demo",
                "notes/a.md",
                "A",
                &none,
                "two",
                Some(&first.revision),
            )
            .unwrap();
        assert_ne!(first.revision, second.revision);
        assert!(matches!(
            store.write(
                "demo",
                "notes/a.md",
                "A",
                &none,
                "three",
                Some(&first.revision)
            ),
            Err(Error::Conflict)
        ));
        assert!(matches!(
            store.write("demo", "notes/b.md", "B", &none, "x", Some(&first.revision)),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn search_and_list_stay_inside_one_project() {
        let (_dir, store) = store();
        let none = Mapping::new();
        store
            .write("demo", "notes/a.md", "Ödeme", &none, "x", None)
            .unwrap();
        store
            .write("other", "notes/a.md", "Ödeme", &none, "y", None)
            .unwrap();
        store
            .write("demo", "decisions/d.md", "Karar", &none, "ödeme", None)
            .unwrap();
        let hits = store
            .search(&["demo"], "odeme", &["notes", "decisions"])
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(store.list("demo", "notes").unwrap().len(), 1);
        assert_eq!(store.list("other", "decisions").unwrap().len(), 0);
    }

    #[test]
    fn edits_made_outside_afterturn_are_picked_up() {
        let (dir, store) = store();
        let notes = dir.path().join("demo/notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(
            notes.join("obsidian.md"),
            "# Elle yazıldı\n\nzebra kelimesi\n",
        )
        .unwrap();
        std::thread::sleep(RESCAN_AFTER);
        let hits = store.search(&["demo"], "zebra", &["notes"]).unwrap();
        assert_eq!(hits[0].doc.title, "Elle yazıldı");
        fs::remove_file(notes.join("obsidian.md")).unwrap();
        std::thread::sleep(RESCAN_AFTER);
        assert!(
            store
                .search(&["demo"], "zebra", &["notes"])
                .unwrap()
                .is_empty()
        );
        assert!(store.list("demo", "notes").unwrap().is_empty());
    }

    #[test]
    fn paths_stay_inside_record_folders() {
        let (_dir, store) = store();
        for path in [
            "../x.md",
            "notes/../../x.md",
            "assets/a.md",
            "notes/.hidden.md",
            "notes/a.txt",
            "notes/.md",
        ] {
            assert!(store.read("demo", path).is_err(), "{path}");
        }
        assert!(matches!(
            store.read("missing", "notes/a.md"),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn legacy_notes_are_converted_when_the_store_opens() {
        let dir = tempfile::tempdir().unwrap();
        let decisions = dir.path().join("demo/decisions");
        fs::create_dir_all(&decisions).unwrap();
        fs::write(
            decisions.join("a.md"),
            "---\ntitle: A\ntype: decision\npermalink: demo/decisions/a\nafterturn_decision:\n  status: accepted\n---\n\nWhy.\n",
        )
        .unwrap();
        let store = Store::open([("demo".into(), dir.path().join("demo"))]).unwrap();
        let doc = store.read("demo", "decisions/a.md").unwrap();
        assert_eq!(doc.text("status"), Some("accepted"));
        assert!(!doc.meta.contains_key("permalink"));
        assert_eq!(doc.body, "Why.\n");
    }
}
