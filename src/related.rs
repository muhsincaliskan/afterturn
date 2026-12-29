//! Which records concern the files being worked on.
//!
//! Nothing is stored for this. A record names files in its own frontmatter,
//! and a handoff names the records it used and carries the changed files
//! Afterturn observed. The links are read from those files each time.

use crate::{
    git,
    memory::{Doc, Error, Outcome},
    records::{Records, SearchHit},
    vault::PERSONAL,
};
use serde::Serialize;
use std::{cmp::Reverse, collections::HashMap, path::Path};

/// Frontmatter key for the repository files or folders a record is about.
pub const FILES: &str = "files";
const MAX_FILES: usize = 20;

/// Why a record is close to the work in progress. Closest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The record names this file.
    NamesFile,
    /// The record names a folder that holds this file.
    NamesFolder,
    /// A handoff that used the record, or that it was learned in, saw this file change.
    ChangedInHandoff,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Near {
    pub file: String,
    pub reason: Reason,
}

/// Bring agent-supplied paths into the form Git reports them in.
pub fn clean_files(files: &mut Vec<String>) -> Outcome<()> {
    if files.len() > MAX_FILES {
        return Err(Error::Invalid(format!(
            "Name at most {MAX_FILES} files or folders."
        )));
    }
    for file in files.iter_mut() {
        let path = file.trim().replace('\\', "/");
        let path = path.trim_start_matches("./").trim_end_matches('/');
        if path.is_empty()
            || path.chars().count() > 400
            || path.starts_with('/')
            || path.chars().any(char::is_control)
            || path.split('/').any(|part| part == "..")
            || path.as_bytes().get(1) == Some(&b':')
        {
            return Err(Error::Invalid(
                "Give files as paths relative to the repository root.".into(),
            ));
        }
        *file = path.to_owned();
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|file| seen.insert(file.clone()));
    Ok(())
}

fn names(record: &[String], working: &[String]) -> Option<Near> {
    let near = |file: &String, reason| Near {
        file: file.clone(),
        reason,
    };
    let exact = working.iter().find(|file| record.contains(file));
    if let Some(file) = exact {
        return Some(near(file, Reason::NamesFile));
    }
    let inside = |file: &&String| {
        record.iter().any(|folder| {
            file.strip_prefix(folder.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    working
        .iter()
        .find(inside)
        .map(|file| near(file, Reason::NamesFolder))
}

impl Records {
    /// The project's records that concern any of these files, by path.
    pub fn near(&self, project: &str, files: &[String]) -> Outcome<HashMap<String, Near>> {
        let mut found: HashMap<String, Near> = HashMap::new();
        if files.is_empty() || project == PERSONAL {
            return Ok(found);
        }
        let mut handoffs = HashMap::new();
        for handoff in self.handoffs(project)? {
            let changed = &handoff.changed_files;
            let Some(file) = files.iter().find(|file| changed.contains(file)) else {
                continue;
            };
            handoffs.insert(handoff.id, file.clone());
            for record in handoff.input.records {
                found.entry(record).or_insert_with(|| Near {
                    file: file.clone(),
                    reason: Reason::ChangedInHandoff,
                });
            }
        }
        for folder in ["notes", "decisions"] {
            for doc in self.store.list(project, folder)? {
                if let Some(near) = names(&doc.list(FILES), files) {
                    found.insert(doc.path.clone(), near);
                } else if let Some(file) = doc.text("learned_from").and_then(|h| handoffs.get(h)) {
                    found.entry(doc.path.clone()).or_insert_with(|| Near {
                        file: file.clone(),
                        reason: Reason::ChangedInHandoff,
                    });
                }
            }
        }
        Ok(found)
    }

    /// Files under way in the project's registered checkout.
    pub async fn working_files(&self, project: &str) -> Vec<String> {
        let Some(root) = self.vault.project(project).and_then(|p| p.repo.clone()) else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || working_files(&root))
            .await
            .unwrap_or_default()
    }
}

pub fn working_files(root: &Path) -> Vec<String> {
    git::working_files(root).unwrap_or_default()
}

/// How far a record's closeness can lift it: naming the very file is worth as
/// much as ten places in the text ranking, the weaker links about three and one.
fn lift(near: Option<&Near>) -> f64 {
    match near.map(|near| near.reason) {
        Some(Reason::NamesFile) => 0.05,
        Some(Reason::NamesFolder) => 0.025,
        Some(Reason::ChangedInHandoff) => 0.0125,
        None => 0.0,
    }
}

/// Reorder text matches by how close they are to the work in progress. A
/// record is only moved, never added or dropped, and replaced decisions stay last.
pub fn rerank(hits: Vec<SearchHit>, near: &HashMap<String, Near>) -> Vec<SearchHit> {
    let mut scored: Vec<_> = hits
        .into_iter()
        .enumerate()
        .map(|(place, mut hit)| {
            hit.near = near.get(&hit.link.path).cloned();
            let score = 1.0 / (10.0 + place as f64) + lift(hit.near.as_ref());
            (hit.link.is_superseded(), score, hit)
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    scored.into_iter().map(|(_, _, hit)| hit).collect()
}

/// Without a query: closest first, then the most recently saved.
pub fn by_closeness(hits: &mut [SearchHit]) {
    hits.sort_by_key(|hit| {
        (
            hit.link.is_superseded(),
            hit.near.as_ref().map(|near| near.reason),
            Reverse(hit.link.updated.clone()),
        )
    });
}

/// The start of a record, for results that no text match leads to.
pub fn opening(doc: &Doc) -> String {
    let words = doc.body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text: String = words.chars().take(200).collect();
    if text.len() < words.len() {
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(files: &[&str]) -> Vec<String> {
        files.iter().map(|file| (*file).to_owned()).collect()
    }

    #[test]
    fn a_folder_covers_its_files_but_not_its_namesakes() {
        let reason = |record: &[&str], working: &[&str]| {
            names(&list(record), &list(working)).map(|near| near.reason)
        };
        assert_eq!(reason(&["src/pay"], &["src/pay"]), Some(Reason::NamesFile));
        assert_eq!(
            reason(&["src/pay"], &["src/pay/a.rs"]),
            Some(Reason::NamesFolder)
        );
        assert_eq!(reason(&["src/pay"], &["src/payments.rs"]), None);
        assert_eq!(reason(&["src/pay/a.rs"], &["src/pay"]), None);
    }

    #[test]
    fn files_are_relative_to_the_repository() {
        let mut files = list(&["./src/a.rs", "src\\a.rs", " docs/ "]);
        clean_files(&mut files).unwrap();
        assert_eq!(files, ["src/a.rs", "docs"]);
        for bad in ["/etc/hosts", "../x", "a/../../b", "C:/x", "", "a\nb"] {
            assert!(clean_files(&mut list(&[bad])).is_err(), "{bad:?}");
        }
    }
}
