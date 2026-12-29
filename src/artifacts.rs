//! Files that are part of a project's memory: an HTML demo, a picture, a
//! diagram, a PDF. Each has a card, a Markdown record that says what the file
//! is, which decisions it belongs to, what replaced it and where it is now.
//!
//! The file stays in the project's repository, or a copy is kept in the vault
//! so that it travels with the memory. The card's own path never changes.

use crate::{
    git,
    history::COMMIT,
    memory::{Doc, Error, Outcome, doc::UPDATED},
    records::{NoteLink, Records, note_path, put_list, required},
    related::clean_files,
    secrets,
    vault::{PERSONAL, Project},
};
use chrono::{SecondsFormat, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value as Yaml};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const FOLDER: &str = "artifacts";
/// Copies kept by Afterturn, inside the project's vault folder.
const COPIES: &str = "assets/artifacts";
/// Frontmatter keys.
const REPO_FILE: &str = "repo_file";
const COPY: &str = "vault_copy";
const HASH: &str = "content_hash";
const RECORDS: &str = "records";
const SUPERSEDED_BY: &str = "superseded_by";

const MIB: u64 = 1024 * 1024;
/// A copy goes into the home's Git history for good, so keep it small.
const MAX_COPY: u64 = 8 * MIB;
const MAX_FILE: u64 = 64 * MIB;
/// What is worth returning to an agent as content.
const MAX_CONTENT: u64 = 2 * MIB;
const MAX_RECORDS: usize = 20;
const MAX_LISTED: usize = 40;
const MAX_BESIDE_NOTES: usize = 5;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The file stays in the project's repository.
    Repo,
    /// A copy in Afterturn is the one to use. The repository file is not removed.
    Afterturn,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactInput {
    pub project_id: String,
    /// Omit to create a card. Supply the artifacts/ path to update it.
    pub path: Option<String>,
    /// Required on updates. Use the revision returned with the card.
    pub revision: Option<String>,
    /// Required for a new card.
    pub title: Option<String>,
    /// What the file shows and what it is for, in words a later search would
    /// use. Required for a new card.
    pub description: Option<String>,
    /// The file, relative to the repository root, or an absolute path inside
    /// one of its worktrees. Required for a new card. On an update, pass it to
    /// record the file's present content, or its new path.
    pub file: Option<String>,
    /// Paths of the decisions and notes it belongs to. Omit on update to keep them.
    pub records: Option<Vec<String>>,
    /// The artifacts/ path of the card this one replaces as the latest version.
    pub replaces: Option<String>,
    /// Where the file to use is kept. A new card starts in repo. Use afterturn
    /// only when the user asks for it.
    pub keep_in: Option<Place>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactSearch {
    pub project_id: String,
    /// Words to find in titles, descriptions and file names. Omit to list the latest ones.
    #[serde(default)]
    pub query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    pub project_id: String,
    /// The artifacts/ path of the card.
    pub path: String,
    /// Return the file itself too, up to 2 MiB. Leave it out when you can open `open_at`.
    #[serde(default)]
    pub content: bool,
}

/// A file compared with the content its card recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Same,
    /// The content differs from what the card describes.
    Changed,
    /// The file is not there on this computer.
    Missing,
    /// The project has no checkout on this computer, or the file cannot be read.
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Artifact {
    pub project_id: String,
    pub path: String,
    pub title: String,
    pub description: String,
    /// Told by the file's name. `application/octet-stream` when it is not a known one.
    pub mime_type: &'static str,
    pub kept_in: Place,
    /// The file in the repository. With `kept_in` afterturn, where it came from.
    pub repo_file: String,
    /// The repository file compared with the recorded content.
    pub repo_state: State,
    /// Afterturn's copy compared with the recorded content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_state: Option<State>,
    /// The file to use, on the computer Afterturn runs on. Absent if it is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_at: Option<PathBuf>,
    /// The repository's commit when the content was recorded. The file may
    /// have been uncommitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// The decisions and notes it belongs to.
    pub records: Vec<NoteLink>,
    /// The latest version, when this is an older one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// The cards this one replaced directly.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaced: Vec<String>,
    pub revision: String,
    /// How many likely credentials this save replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub masked_secrets: Option<usize>,
}

/// A card in short, next to the record it belongs to or in a list.
#[derive(Clone, Debug, Serialize)]
pub struct ArtifactLink {
    pub path: String,
    pub title: String,
    pub repo_file: String,
    pub kept_in: Place,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
}

impl ArtifactLink {
    fn from_doc(doc: &Doc) -> Option<Self> {
        Some(Self {
            path: doc.path.clone(),
            title: doc.title.clone(),
            repo_file: doc.text(REPO_FILE)?.to_owned(),
            kept_in: kept_in(&doc.meta),
            superseded_by: doc.text(SUPERSEDED_BY).map(str::to_owned),
        })
    }
}

impl Artifact {
    fn content(&self, limit: u64) -> Outcome<Content> {
        let Some(path) = &self.open_at else {
            return Err(Error::Missing(
                "The file is not on the computer Afterturn runs on. Read the card without content to see where it was.".into(),
            ));
        };
        let unreadable = |_| Error::Unavailable;
        if fs::metadata(path).map_err(unreadable)?.len() > limit {
            return invalid(format!(
                "The file is larger than {} MiB. Open it at open_at instead.",
                limit / MIB
            ));
        }
        Ok(Content {
            name: self.repo_file.clone(),
            bytes: fs::read(path).map_err(unreadable)?,
        })
    }
}

pub fn mime_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "html" | "htm" => "text/html",
        "md" => "text/markdown",
        "txt" | "css" | "js" | "ts" | "json" | "mmd" | "csv" => "text/plain",
        "drawio" => "application/vnd.jgraph.mxfile",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// The file behind a card, for a client that cannot open it itself.
pub struct Content {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn kept_in(meta: &Mapping) -> Place {
    match meta.contains_key(COPY) {
        true => Place::Afterturn,
        false => Place::Repo,
    }
}

fn invalid<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Error::Invalid(message.into()))
}

fn card_path(path: &str) -> Outcome<()> {
    match path.split_once('/') {
        Some((FOLDER, _)) => Ok(()),
        _ => invalid("Use a card path under artifacts/ in this project."),
    }
}

/// A hash of the content. Line endings do not count in text, because Git may
/// check the same file out with different ones on another computer.
fn content_hash(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    if std::str::from_utf8(bytes).is_ok() && !bytes.contains(&0) {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            match part.strip_suffix(b"\r\n") {
                Some(line) => {
                    hash.update(line);
                    hash.update(b"\n");
                }
                None => hash.update(part),
            }
        }
    } else {
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

/// Read a file below `root`. A link that leads outside is refused.
fn read_below(root: &Path, file: &str) -> Result<(PathBuf, Vec<u8>), State> {
    let state = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => State::Missing,
        _ => State::Unknown,
    };
    let root = root.canonicalize().map_err(state)?;
    let path = root.join(file).canonicalize().map_err(state)?;
    let meta = fs::metadata(&path).map_err(state)?;
    if !path.starts_with(&root) || !meta.is_file() || meta.len() > MAX_FILE {
        return Err(State::Unknown);
    }
    let bytes = fs::read(&path).map_err(state)?;
    Ok((path, bytes))
}

fn compare(root: Option<&Path>, file: &str, recorded: &str) -> (State, Option<PathBuf>) {
    let Some(root) = root else {
        return (State::Unknown, None);
    };
    match read_below(root, file) {
        Ok((path, bytes)) if content_hash(&bytes) == recorded => (State::Same, Some(path)),
        Ok((path, _)) => (State::Changed, Some(path)),
        Err(state) => (state, None),
    }
}

/// The checkout and the path in it that `file` names.
fn locate(repo: &Path, file: &str) -> Outcome<(PathBuf, String)> {
    let given = Path::new(file.trim());
    let (root, relative) = if given.is_absolute() {
        let outside = || {
            Error::Invalid(
                "This file is not in the project's repository. Copy it there first, or name one that is."
                    .into(),
            )
        };
        let path = given
            .canonicalize()
            .map_err(|_| Error::Missing("The file was not found on this computer.".into()))?;
        let root = path.parent().and_then(git::toplevel).ok_or_else(outside)?;
        let shared = git::repository(&root).ok_or_else(outside)?;
        if git::repository(repo) != Some(shared) {
            return Err(outside());
        }
        let relative = path.strip_prefix(&root).map_err(|_| outside())?;
        let relative = relative.to_str().ok_or_else(outside)?.to_owned();
        (root, relative)
    } else {
        (repo.to_owned(), file.to_owned())
    };
    let mut files = vec![relative];
    clean_files(&mut files)?;
    let [relative] = files.try_into().expect("one file stays one file");
    if relative
        .split('/')
        .any(|part| part.eq_ignore_ascii_case(".git"))
    {
        return invalid("Name a file of the project, not of its Git data.");
    }
    Ok((root, relative))
}

/// Put a copy in the vault. The name carries the content, so a newer copy
/// never overwrites an older one.
fn store_copy(folder: &Path, card: &str, file: &str, bytes: &[u8]) -> Outcome<String> {
    if bytes.len() as u64 > MAX_COPY {
        return invalid(
            "Afterturn keeps copies up to 8 MiB, because they stay in the home's Git history. Leave this file in the repository.",
        );
    }
    if let Ok(text) = std::str::from_utf8(bytes)
        && !secrets::find(text).is_empty()
    {
        return invalid(
            "This file seems to contain a password or token, so Afterturn did not copy it. Remove it from the file, or leave the file in the repository.",
        );
    }
    let name = file.rsplit('/').next().unwrap_or(file);
    let id = card
        .trim_start_matches("artifacts/")
        .trim_end_matches(".md");
    let copy = format!("{COPIES}/{id}/{}/{name}", &content_hash(bytes)[..12]);
    let target = folder.join(&copy);
    let failed = |error: std::io::Error| {
        tracing::warn!("cannot keep a copy in the vault: {error}");
        Error::Unavailable
    };
    let parent = target.parent().expect("a copy has a folder");
    fs::create_dir_all(parent).map_err(failed)?;
    let real = |path: &Path| path.canonicalize().map_err(failed);
    if !real(parent)?.starts_with(real(folder)?) {
        return Err(Error::Unavailable);
    }
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(failed)?;
    staged.write_all(bytes).map_err(failed)?;
    staged.as_file().sync_all().map_err(failed)?;
    staged
        .persist(&target)
        .map_err(|error| failed(error.error))?;
    Ok(copy)
}

impl Records {
    fn card(&self, project: &str, path: &str) -> Outcome<Doc> {
        card_path(path)?;
        let doc = self.store.read(project, path)?;
        if doc.text(REPO_FILE).is_none() {
            return invalid("This record does not name a file.");
        }
        Ok(doc)
    }

    fn check_links(&self, project: &str, paths: &mut Vec<String>) -> Outcome<()> {
        if paths.len() > MAX_RECORDS {
            return invalid(format!("Name at most {MAX_RECORDS} records."));
        }
        let mut seen = std::collections::HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        for path in paths {
            note_path(path)?;
            self.store
                .read(project, path)
                .map_err(|error| match error {
                    Error::Missing(_) => {
                        Error::Missing(format!("{path} in records was not found in this project."))
                    }
                    other => other,
                })?;
        }
        Ok(())
    }

    pub async fn save_artifact(&self, input: ArtifactInput) -> Outcome<Artifact> {
        let _guard = self.artifact_writes.lock().await;
        let records = self.clone();
        tokio::task::spawn_blocking(move || records.write_artifact(input))
            .await
            .unwrap_or(Err(Error::Unavailable))
    }

    fn write_artifact(&self, mut input: ArtifactInput) -> Outcome<Artifact> {
        let project = self.work_project(&input.project_id)?;
        let id = project.id.as_str();
        let current = match (&input.path, &input.revision) {
            (None, None) => None,
            (Some(path), Some(revision)) => {
                let doc = self.card(id, path)?;
                if &doc.revision != revision {
                    return Err(Error::Conflict);
                }
                Some(doc)
            }
            _ => return invalid("Updates require the card's path and revision."),
        };
        let mut title = match (input.title.take(), &current) {
            (Some(title), _) => title.trim().to_owned(),
            (None, Some(doc)) => doc.title.clone(),
            (None, None) => return invalid("A new card needs a title."),
        };
        let mut description = match (input.description.take(), &current) {
            (Some(text), _) => text,
            (None, Some(doc)) => doc.body.clone(),
            (None, None) => return invalid("A new card needs a description."),
        };
        required(&title, "Title", 160)?;
        required(&description, "Description", 8000)?;
        if description.trim_start().starts_with("---") {
            return invalid("Send the description without a frontmatter block.");
        }
        let masked = secrets::mask(&mut title) + secrets::mask(&mut description);
        if let Some(records) = &mut input.records {
            self.check_links(id, records)?;
        }
        let path = match &current {
            Some(doc) => doc.path.clone(),
            None => format!("{FOLDER}/{}.md", crate::naming::record_name(&title)),
        };
        let replaced = match &input.replaces {
            Some(older) => Some(self.replaceable(id, &path, current.as_ref(), older)?),
            None => None,
        };

        let mut meta = current
            .as_ref()
            .map_or_else(Mapping::new, |doc| doc.meta.clone());
        let place = input.keep_in.unwrap_or(kept_in(&meta));
        let moves = place != kept_in(&meta);
        if let Some(file) = &input.file {
            self.record_file(project, &path, file, place, &mut meta)?;
        } else if current.is_none() {
            return invalid("A new card needs a file.");
        } else if moves {
            self.move_file(project, &path, place, &mut meta)?;
        }
        if let Some(records) = &input.records {
            put_list(&mut meta, RECORDS, records);
        }
        self.only_card_for_file(id, &path, &meta)?;
        touch(&mut meta);
        let doc = self.store.write(
            id,
            &path,
            &title,
            &meta,
            &description,
            input.revision.as_deref(),
        )?;
        if let Some(older) = replaced {
            let mut meta = older.meta.clone();
            meta.insert(SUPERSEDED_BY.into(), path.as_str().into());
            touch(&mut meta);
            self.store.write(
                id,
                &older.path,
                &older.title,
                &meta,
                &older.body,
                Some(&older.revision),
            )?;
        }
        let mut artifact = self.describe(id, &doc)?;
        artifact.masked_secrets = (masked > 0).then_some(masked);
        Ok(artifact)
    }

    /// The card that `path` may replace. Only the latest versions can be
    /// linked, so the versions form a line that has an end.
    fn replaceable(
        &self,
        project: &str,
        path: &str,
        current: Option<&Doc>,
        older: &str,
    ) -> Outcome<Doc> {
        let doc = self.card(project, older)?;
        if older == path {
            return invalid("A card cannot replace itself.");
        }
        if current.is_some_and(|doc| doc.text(SUPERSEDED_BY).is_some()) {
            return invalid("This card was itself replaced. Use the latest version.");
        }
        match doc.text(SUPERSEDED_BY) {
            Some(newer) if newer != path => invalid(format!(
                "{older} was already replaced by {newer}. Replace the latest version."
            )),
            _ => Ok(doc),
        }
    }

    /// Record the present content of a repository file, and copy it if asked.
    fn record_file(
        &self,
        project: &Project,
        card: &str,
        file: &str,
        place: Place,
        meta: &mut Mapping,
    ) -> Outcome<()> {
        let Some(repo) = &project.repo else {
            return invalid(
                "This project has no checkout on this computer. Register one with `afterturn project add <id> --repo <checkout>`.",
            );
        };
        let (root, file) = locate(repo, file)?;
        let (_, bytes) = read_below(&root, &file).map_err(|state| match state {
            State::Missing => Error::Missing(format!(
                "{file} was not found in the project's checkout. In another worktree, pass its absolute path."
            )),
            _ => Error::Invalid(format!(
                "{file} must be a readable file inside the repository, at most 64 MiB."
            )),
        })?;
        meta.remove(COPY);
        if place == Place::Afterturn {
            let copy = store_copy(&self.vault.folder(&project.id), card, &file, &bytes)?;
            meta.insert(COPY.into(), copy.into());
        }
        meta.insert(REPO_FILE.into(), file.into());
        meta.insert(HASH.into(), content_hash(&bytes).into());
        meta.remove(COMMIT);
        if let Some(git) = git::snapshot(&root) {
            meta.insert(COMMIT.into(), git.commit.into());
        }
        Ok(())
    }

    /// Change where the file to use is kept, without losing a version of it.
    fn move_file(
        &self,
        project: &Project,
        card: &str,
        place: Place,
        meta: &mut Mapping,
    ) -> Outcome<()> {
        let text = |key: &str| meta.get(key).and_then(Yaml::as_str).unwrap_or_default();
        let file = text(REPO_FILE).to_owned();
        let (state, _) = compare(project.repo.as_deref(), &file, text(HASH));
        match (place, state) {
            (_, State::Same) => self.record_file(project, card, &file, place, meta),
            (_, State::Changed) => invalid(format!(
                "{file} in the repository differs from the recorded content. Check it, then pass file as well to use its present content."
            )),
            (Place::Afterturn, _) => invalid(format!(
                "{file} is not in the project's checkout on this computer, so there is nothing to copy."
            )),
            (Place::Repo, _) => invalid(format!(
                "{file} is not in the project's checkout on this computer. Put it back there first, or keep the copy in Afterturn."
            )),
        }
    }

    /// One current card per file, so there is one answer to which is the latest.
    fn only_card_for_file(&self, project: &str, path: &str, meta: &Mapping) -> Outcome<()> {
        if meta.contains_key(SUPERSEDED_BY) {
            return Ok(());
        }
        let file = meta.get(REPO_FILE).and_then(Yaml::as_str);
        let other = self.store.list(project, FOLDER)?.into_iter().find(|doc| {
            doc.path != path && doc.text(REPO_FILE) == file && doc.text(SUPERSEDED_BY).is_none()
        });
        match other {
            Some(other) => invalid(format!(
                "{} already describes this file. Read that card and update it.",
                other.path
            )),
            None => Ok(()),
        }
    }

    /// The end of the line of versions. None for the latest one itself.
    fn latest_version(&self, project: &str, doc: &Doc) -> Option<String> {
        // Files edited by hand can hold a cycle, so visit each one once.
        let mut seen = vec![doc.path.clone()];
        let mut next = doc.text(SUPERSEDED_BY)?.to_owned();
        while !seen.contains(&next) {
            seen.push(next.clone());
            match self.card(project, &next).ok()?.text(SUPERSEDED_BY) {
                Some(newer) => next = newer.to_owned(),
                None => return Some(next),
            }
        }
        None
    }

    fn describe(&self, project: &str, doc: &Doc) -> Outcome<Artifact> {
        let link = ArtifactLink::from_doc(doc)
            .ok_or_else(|| Error::Invalid("This record does not name a file.".into()))?;
        let recorded = doc.text(HASH).unwrap_or_default();
        let repo = self.vault.project(project).and_then(|p| p.repo.as_deref());
        let (repo_state, in_repo) = compare(repo, &link.repo_file, recorded);
        let copy = doc.text(COPY).map(|copy| {
            // Only what Afterturn itself kept, whatever the card was edited to say.
            let kept = copy.strip_prefix(COPIES).and_then(|c| c.strip_prefix('/'));
            let root = self.vault.folder(project).join(COPIES);
            kept.map_or((State::Unknown, None), |kept| {
                compare(Some(&root), kept, recorded)
            })
        });
        let (copy_state, open_at) = match copy {
            Some((state, path)) => (Some(state), path),
            None => (None, in_repo),
        };
        let records = doc.list(RECORDS);
        let records = records
            .iter()
            .filter_map(|path| NoteLink::from_doc(&self.store.read(project, path).ok()?))
            .collect();
        let mut replaced: Vec<_> = self
            .store
            .list(project, FOLDER)?
            .iter()
            .filter(|other| other.text(SUPERSEDED_BY) == Some(&doc.path))
            .map(|other| other.path.clone())
            .collect();
        replaced.sort();
        Ok(Artifact {
            project_id: project.to_owned(),
            path: link.path,
            title: link.title,
            description: doc.body.trim_end().to_owned(),
            mime_type: mime_type(&link.repo_file),
            kept_in: link.kept_in,
            repo_file: link.repo_file,
            repo_state,
            copy_state,
            open_at,
            commit: doc.text(COMMIT).map(str::to_owned),
            updated: doc.updated().map(str::to_owned),
            records,
            latest: self.latest_version(project, doc),
            replaced,
            revision: doc.revision.clone(),
            masked_secrets: None,
        })
    }

    pub async fn read_artifact(&self, input: ArtifactRef) -> Outcome<(Artifact, Option<Content>)> {
        let records = self.clone();
        tokio::task::spawn_blocking(move || {
            let project = records.work_project(&input.project_id)?;
            let doc = records.card(&project.id, &input.path)?;
            let artifact = records.describe(&project.id, &doc)?;
            if !input.content {
                return Ok((artifact, None));
            }
            let content = artifact.content(MAX_CONTENT)?;
            Ok((artifact, Some(content)))
        })
        .await
        .unwrap_or(Err(Error::Unavailable))
    }

    /// The file itself, for the dashboard.
    pub async fn artifact_file(&self, project: String, path: String) -> Outcome<Content> {
        let records = self.clone();
        tokio::task::spawn_blocking(move || {
            let project = records.work_project(&project)?;
            let doc = records.card(&project.id, &path)?;
            records.describe(&project.id, &doc)?.content(MAX_FILE)
        })
        .await
        .unwrap_or(Err(Error::Unavailable))
    }

    /// Cards that match, or the latest ones without a query. An older version
    /// is found too, and names the latest.
    pub async fn find_artifacts(&self, input: ArtifactSearch) -> Outcome<Vec<Artifact>> {
        let records = self.clone();
        tokio::task::spawn_blocking(move || {
            let project = records.work_project(&input.project_id)?;
            let docs = if input.query.trim().is_empty() {
                records.current_artifacts(&project.id)?
            } else {
                required(&input.query, "Search query", 500)?;
                let found = records
                    .store
                    .search(&[&project.id], input.query.trim(), &[FOLDER])?;
                let mut docs: Vec<_> = found.into_iter().map(|found| found.doc).collect();
                docs.retain(|doc| doc.text(REPO_FILE).is_some());
                docs.sort_by_key(|doc| doc.text(SUPERSEDED_BY).is_some());
                docs
            };
            docs.iter()
                .take(MAX_LISTED)
                .map(|doc| records.describe(&project.id, doc))
                .collect()
        })
        .await
        .unwrap_or(Err(Error::Unavailable))
    }

    /// The best matches in short, to show beside a search for notes.
    pub fn artifact_matches(&self, project: &str, query: &str) -> Outcome<Vec<ArtifactLink>> {
        if project == PERSONAL || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let found = self.store.search(&[project], query.trim(), &[FOLDER])?;
        let mut links: Vec<_> = found
            .iter()
            .filter_map(|found| ArtifactLink::from_doc(&found.doc))
            .collect();
        links.sort_by_key(|link| link.superseded_by.is_some());
        links.truncate(MAX_BESIDE_NOTES);
        Ok(links)
    }

    /// Cards that nothing replaced, last saved first.
    fn current_artifacts(&self, project: &str) -> Outcome<Vec<std::sync::Arc<Doc>>> {
        let mut docs = self.store.list(project, FOLDER)?;
        docs.retain(|doc| doc.text(REPO_FILE).is_some() && doc.text(SUPERSEDED_BY).is_none());
        docs.sort_by(|a, b| (b.updated(), &a.path).cmp(&(a.updated(), &b.path)));
        Ok(docs)
    }

    /// The same, in short.
    pub fn artifact_links(&self, project: &str) -> Outcome<Vec<ArtifactLink>> {
        if project == PERSONAL {
            return Ok(Vec::new());
        }
        let docs = self.current_artifacts(project)?;
        Ok(docs
            .iter()
            .filter_map(|doc| ArtifactLink::from_doc(doc))
            .collect())
    }

    /// Every version of the files that belong to a note or decision.
    pub fn artifacts_of(&self, project: &str, record: &str) -> Outcome<Vec<ArtifactLink>> {
        let mut links: Vec<_> = self
            .store
            .list(project, FOLDER)?
            .iter()
            .filter(|doc| doc.list(RECORDS).iter().any(|path| path == record))
            .filter_map(|doc| ArtifactLink::from_doc(doc))
            .collect();
        links.sort_by_key(|link| (link.superseded_by.is_some(), link.title.to_lowercase()));
        Ok(links)
    }
}

fn touch(meta: &mut Mapping) {
    meta.insert(
        UPDATED.into(),
        Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true).into(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_do_not_count_as_a_change_in_text() {
        assert_eq!(content_hash(b"a\r\nb\r\n"), content_hash(b"a\nb\n"));
        assert_ne!(content_hash(b"a\nb"), content_hash(b"a\nb\n"));
        assert_ne!(content_hash(b"\0a\r\n"), content_hash(b"\0a\n"));
    }

    #[test]
    fn files_are_read_only_below_their_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir(&root).unwrap();
        fs::write(dir.path().join("outside.txt"), "x").unwrap();
        fs::write(root.join("in.txt"), "x").unwrap();
        assert!(read_below(&root, "in.txt").is_ok());
        assert_eq!(read_below(&root, "../outside.txt"), Err(State::Unknown));
        assert_eq!(read_below(&root, "gone.txt"), Err(State::Missing));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("outside.txt"), root.join("link")).unwrap();
            assert_eq!(read_below(&root, "link"), Err(State::Unknown));
        }
    }
}
