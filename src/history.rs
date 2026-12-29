//! How a record came to say what it says: the decisions it replaced or was
//! replaced by, the handoffs that used it, and its earlier versions.
//!
//! Earlier versions come from the Git history of the vault, so there is one
//! per sync, not one per save.

use crate::{
    git,
    memory::{Doc, Error, Outcome},
    records::{NoteLink, NoteRef, Records, note_path},
    related::FILES,
    secrets,
    vault::PERSONAL,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use similar::TextDiff;
use std::{
    collections::{HashSet, VecDeque},
    path::Path,
};

const MAX_REVISIONS: usize = 30;
const MAX_DIFF: usize = 6000;
/// Frontmatter key for the commit a record was created at.
pub const COMMIT: &str = "git_commit";

#[derive(Debug, Serialize)]
pub struct History {
    /// The decisions this one replaced, itself, and those that replaced it,
    /// oldest first. Empty when nothing was replaced.
    pub chain: Vec<NoteLink>,
    /// Handoffs that name this record or that it was learned in, newest first.
    pub handoffs: Vec<UsedIn>,
    /// Repository files or folders the record says it is about.
    pub files: Vec<String>,
    /// The project commit Afterturn observed when the record was created.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Synced versions, newest first.
    pub revisions: Vec<Revision>,
    /// False when the vault is not in a Git repository, so only the current text is known.
    pub versioned: bool,
}

#[derive(Debug, Serialize)]
pub struct UsedIn {
    pub id: String,
    pub agent: String,
    pub recorded_at: DateTime<Utc>,
    pub goal: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Changes Afterturn observed since the handoff before it.
    pub changed_files: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Revision {
    /// The vault commit. Absent for a save that is not synced yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_commit: Option<String>,
    /// When the record was saved, or synced if the record does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// How the text differs from the version before. Absent for the oldest
    /// version listed and when only the title or status changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

/// What a record said at an earlier version.
#[derive(Debug, Serialize)]
pub struct PastText {
    pub markdown: String,
}

struct Version {
    commit: Option<(String, String)>,
    doc: Doc,
}

impl Version {
    fn status(&self) -> Option<&str> {
        self.doc.text("status")
    }

    fn says_the_same(&self, other: &Self) -> bool {
        self.doc.title == other.doc.title
            && self.status() == other.status()
            && self.doc.body == other.doc.body
    }
}

/// Distinct versions, newest first. None outside a Git repository.
fn versions(folder: &Path, current: Doc) -> Option<Vec<Version>> {
    let path = current.path.clone();
    let commits = git::file_commits(folder, &path, MAX_REVISIONS)?;
    let synced = commits.into_iter().filter_map(|(id, at)| {
        let bytes = git::file_at(folder, &id, &path)?;
        Some(Version {
            doc: Doc::parse(&path, &bytes),
            commit: Some((id, at)),
        })
    });
    let mut versions: Vec<Version> = vec![Version {
        commit: None,
        doc: current,
    }];
    for older in synced {
        // Keep the older of two equal ones: that is when the text appeared.
        if versions.last().is_some_and(|v| v.says_the_same(&older)) {
            versions.pop();
        }
        versions.push(older);
    }
    Some(versions)
}

fn diff(old: &str, new: &str) -> Option<String> {
    if old == new {
        return None;
    }
    let mut text = TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(1)
        .to_string();
    // A credential removed from the record is still in its history.
    secrets::mask(&mut text);
    if text.chars().count() > MAX_DIFF {
        text = text.chars().take(MAX_DIFF).collect();
        text.push_str("\n…\n");
    }
    Some(text)
}

fn revisions(versions: &[Version]) -> Vec<Revision> {
    versions
        .iter()
        .enumerate()
        .map(|(index, version)| {
            let (commit, synced) = version.commit.clone().unzip();
            let mut title = version.doc.title.clone();
            secrets::mask(&mut title);
            Revision {
                vault_commit: commit,
                at: version.doc.updated().map(str::to_owned).or(synced),
                title,
                status: version.status().map(str::to_owned),
                diff: versions
                    .get(index + 1)
                    .and_then(|older| diff(&older.doc.body, &version.doc.body)),
            }
        })
        .collect()
}

impl Records {
    pub async fn history(&self, input: NoteRef) -> Outcome<History> {
        note_path(&input.path)?;
        let (project, path) = (input.project_id, input.path);
        let doc = self.store.read(&project, &path)?;
        let learned_from = doc.text("learned_from").map(str::to_owned);
        let handoffs = match project.as_str() {
            PERSONAL => Vec::new(),
            _ => self.handoffs(&project)?,
        };
        let handoffs = handoffs
            .into_iter()
            .filter(|h| h.input.records.contains(&path) || learned_from.as_ref() == Some(&h.id))
            .map(|h| UsedIn {
                id: h.id,
                agent: h.input.agent,
                recorded_at: h.recorded_at,
                goal: h.input.goal,
                commit: h.observed_git.map(|git| git.commit),
                changed_files: h.changed_files,
            })
            .collect();
        let chain = self.chain(&project, &path)?;
        let (files, commit) = (doc.list(FILES), doc.text(COMMIT).map(str::to_owned));
        let folder = self.vault.folder(&project);
        let versions = tokio::task::spawn_blocking(move || versions(&folder, doc))
            .await
            .ok()
            .flatten();
        Ok(History {
            chain,
            handoffs,
            files,
            commit,
            versioned: versions.is_some(),
            revisions: revisions(&versions.unwrap_or_default()),
        })
    }

    /// The text of a record at one synced version.
    pub async fn version(&self, input: NoteRef, commit: String) -> Outcome<PastText> {
        note_path(&input.path)?;
        self.store.read(&input.project_id, &input.path)?;
        let folder = self.vault.folder(&input.project_id);
        tokio::task::spawn_blocking(move || {
            // Only a commit of this file, never any other object in the vault.
            git::file_commits(&folder, &input.path, MAX_REVISIONS)?
                .into_iter()
                .find(|(id, _)| *id == commit)?;
            let doc = Doc::parse(&input.path, &git::file_at(&folder, &commit, &input.path)?);
            let mut markdown = doc.body;
            secrets::mask(&mut markdown);
            Some(PastText { markdown })
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| Error::Missing("This version is not in the vault’s history.".into()))
    }

    /// Every decision linked to this one by replacement, oldest first.
    fn chain(&self, project: &str, path: &str) -> Outcome<Vec<NoteLink>> {
        let mut links: Vec<NoteLink> = self
            .store
            .list(project, "decisions")?
            .iter()
            .filter_map(|doc| NoteLink::from_doc(doc))
            .collect();
        NoteLink::sort(&mut links);
        // Files edited by hand can hold a cycle, so visit each one once.
        let mut seen = HashSet::from([path.to_owned()]);
        let mut order = VecDeque::from([path.to_owned()]);
        let mut next = 0;
        while let Some(newer) = order.get(next).cloned() {
            for link in &links {
                if link.superseded_by.as_ref() == Some(&newer) && seen.insert(link.path.clone()) {
                    order.push_back(link.path.clone());
                }
            }
            next += 1;
        }
        let mut order: Vec<_> = order.into_iter().rev().collect();
        let successor = |path: &String| {
            links
                .iter()
                .find(|link| &link.path == path)
                .and_then(|link| link.superseded_by.clone())
        };
        while let Some(newer) = order.last().and_then(successor) {
            if !seen.insert(newer.clone()) {
                break;
            }
            order.push(newer);
        }
        if order.len() == 1 {
            return Ok(Vec::new());
        }
        Ok(order
            .iter()
            .filter_map(|path| {
                let at = links.iter().position(|link| &link.path == path)?;
                Some(links.swap_remove(at))
            })
            .collect())
    }
}
