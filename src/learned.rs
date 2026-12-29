//! What a session learned, from an agent's suggestion to a note.
//!
//! An agent can attach a few suggestions to a handoff. Each waits in the
//! project's `learned/` folder, out of search and out of agents' sight, until
//! the developer keeps or discards it in the dashboard. Keeping one writes an
//! ordinary note that names the handoff and commit it came from. The
//! suggestion's own file stays, so the same thing is not suggested again.

use crate::{
    memory::{Doc, Error, Outcome, doc::UPDATED},
    naming::record_name,
    records::{Handoff, Records, required},
    vault::PERSONAL,
};
use chrono::{SecondsFormat, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_yaml::Mapping;
use std::collections::HashSet;

const FOLDER: &str = "learned";
const MAX_PER_HANDOFF: usize = 3;
const STATE: &str = "state";
const KEPT: &str = "kept";
const DISCARDED: &str = "discarded";
const HANDOFF: &str = "learned_from";
const AGENT: &str = "learned_by";
const AT: &str = "learned_at";
const COMMIT: &str = "git_commit";

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Learned {
    /// The finding as one short sentence that makes sense on its own.
    pub title: String,
    /// Why it holds and when it applies, in a few sentences of Markdown.
    pub text: String,
}

/// Where a kept note came from.
#[derive(Clone, Debug, Serialize)]
pub struct Origin {
    pub handoff: String,
    pub agent: String,
    pub learned_at: String,
    /// The commit Afterturn observed at the handoff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl Origin {
    pub fn from_doc(doc: &Doc) -> Option<Self> {
        let text = |key| doc.text(key).map(str::to_owned);
        Some(Self {
            handoff: text(HANDOFF)?,
            agent: text(AGENT)?,
            learned_at: text(AT)?,
            commit: text(COMMIT),
        })
    }

    fn put(&self, meta: &mut Mapping) {
        meta.insert(HANDOFF.into(), self.handoff.as_str().into());
        meta.insert(AGENT.into(), self.agent.as_str().into());
        meta.insert(AT.into(), self.learned_at.as_str().into());
        if let Some(commit) = &self.commit {
            meta.insert(COMMIT.into(), commit.as_str().into());
        }
    }
}

/// A suggestion the developer has not decided on.
#[derive(Debug, Serialize)]
pub struct Suggestion {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub text: String,
    #[serde(flatten)]
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Keep,
    Discard,
    /// Take back a discard.
    Restore,
}

#[derive(Debug, Serialize)]
pub struct Reviewed {
    /// The note a kept suggestion became.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

pub fn check(items: &[Learned]) -> Outcome<()> {
    if items.len() > MAX_PER_HANDOFF {
        return Err(Error::Invalid(format!(
            "Suggest at most {MAX_PER_HANDOFF} things learned. Choose the ones later sessions need most."
        )));
    }
    for item in items {
        required(&item.title, "Learned title", 160)?;
        required(&item.text, "Learned text", 2000)?;
    }
    Ok(())
}

fn key(title: &str) -> String {
    let words: Vec<_> = title.split_whitespace().collect();
    words.join(" ").trim_end_matches('.').to_lowercase()
}

impl Records {
    /// Store a handoff's suggestions. Those already known or already decided
    /// on are taken out of the handoff and returned by title.
    pub fn suggest(&self, handoff: &mut Handoff) -> Outcome<Vec<String>> {
        let project = handoff.input.project_id.clone();
        let mut known = HashSet::new();
        for folder in [FOLDER, "notes", "decisions"] {
            known.extend(
                self.store
                    .list(&project, folder)?
                    .iter()
                    .map(|doc| key(&doc.title)),
            );
        }
        let mut repeated = Vec::new();
        handoff.input.learned.retain(|item| {
            let new = known.insert(key(&item.title));
            if !new {
                repeated.push(item.title.clone());
            }
            new
        });
        let origin = Origin {
            handoff: handoff.id.clone(),
            agent: handoff.input.agent.clone(),
            learned_at: handoff
                .recorded_at
                .to_rfc3339_opts(SecondsFormat::Secs, true),
            commit: handoff.observed_git.as_ref().map(|git| git.commit.clone()),
        };
        for (index, item) in handoff.input.learned.iter().enumerate() {
            let mut meta = Mapping::new();
            origin.put(&mut meta);
            self.store.write(
                &project,
                &format!("{FOLDER}/{}-{}.md", record_name(&item.title), index + 1),
                item.title.trim(),
                &meta,
                &item.text,
                None,
            )?;
        }
        Ok(repeated)
    }

    /// Suggestions waiting for the developer in one project, newest first.
    pub fn suggestions(&self, project: &str) -> Outcome<Vec<Suggestion>> {
        let mut waiting: Vec<_> = self
            .store
            .list(project, FOLDER)?
            .iter()
            .filter(|doc| doc.text(STATE).is_none())
            .filter_map(|doc| {
                Some(Suggestion {
                    id: doc.stem().to_owned(),
                    project_id: project.to_owned(),
                    title: doc.title.clone(),
                    text: doc.body.trim().to_owned(),
                    origin: Origin::from_doc(doc)?,
                })
            })
            .collect();
        // The name ends with the suggestion's place in its handoff.
        let place = |id: &str| id.rsplit('-').next().and_then(|n| n.parse::<usize>().ok());
        waiting.sort_by(|a, b| {
            (&b.origin.learned_at, place(&a.id), &a.id).cmp(&(
                &a.origin.learned_at,
                place(&b.id),
                &b.id,
            ))
        });
        Ok(waiting)
    }

    /// Decide on a suggestion. Repeating a decision changes nothing.
    pub fn review(&self, project: &str, id: &str, review: Review) -> Outcome<Reviewed> {
        let path = format!("{FOLDER}/{id}.md");
        let suggestion = self.store.read(project, &path)?;
        let state = suggestion.text(STATE);
        let note = format!("notes/{id}.md");
        let wanted = match review {
            Review::Keep => Some(KEPT),
            Review::Discard => Some(DISCARDED),
            Review::Restore => None,
        };
        let changes = state != wanted;
        if changes && state.is_some_and(|state| state == KEPT || review != Review::Restore) {
            return Err(Error::Invalid(
                "This suggestion was already decided on.".into(),
            ));
        }
        if changes {
            if review == Review::Keep {
                let origin = Origin::from_doc(&suggestion).ok_or_else(|| {
                    Error::Invalid("This suggestion does not name its handoff.".into())
                })?;
                let mut meta = Mapping::new();
                origin.put(&mut meta);
                meta.insert(
                    UPDATED.into(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true).into(),
                );
                let (title, body) = (&suggestion.title, &suggestion.body);
                match self.store.write(project, &note, title, &meta, body, None) {
                    // An earlier attempt stopped between the two files.
                    Ok(_) | Err(Error::Conflict) => {}
                    Err(error) => return Err(error),
                }
            }
            let mut meta = suggestion.meta.clone();
            meta.remove(STATE);
            if let Some(wanted) = wanted {
                meta.insert(STATE.into(), wanted.into());
            }
            self.store.write(
                project,
                &path,
                &suggestion.title,
                &meta,
                &suggestion.body,
                Some(&suggestion.revision),
            )?;
        }
        Ok(Reviewed {
            path: (review == Review::Keep).then_some(note),
        })
    }

    /// Path and title of the notes kept from handoffs, newest first.
    pub fn kept(&self, project: &str) -> Outcome<Vec<(String, String)>> {
        if project == PERSONAL {
            return Ok(Vec::new());
        }
        let mut kept: Vec<_> = self
            .store
            .list(project, "notes")?
            .iter()
            .filter_map(|doc| {
                let at = Origin::from_doc(doc)?.learned_at;
                Some((at, doc.path.clone(), doc.title.clone()))
            })
            .collect();
        kept.sort_by(|a, b| b.cmp(a));
        Ok(kept
            .into_iter()
            .map(|(_, path, title)| (path, title))
            .collect())
    }
}
