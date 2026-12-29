use crate::{
    artifacts::ArtifactLink,
    classification::{Classification, NoteRole},
    decision::{Decision, SuccessorChain},
    git::{self, RefState, Snapshot},
    history::COMMIT,
    learned::{self, Learned, Origin, Suggestion},
    memory::{Doc, Error, Outcome, Store, doc::UPDATED},
    naming::{link_between, record_name},
    related::{self, FILES, Near},
    secrets,
    vault::{PERSONAL, Project, Vault},
};
use chrono::{DateTime, SecondsFormat, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use serde_yaml::{Mapping, Value as Yaml};
use std::{collections::HashSet, sync::Arc};
use tokio::sync::Mutex;
use url::Url;

/// Frontmatter keys for decision metadata: (API field, file key).
const DECISION_KEYS: [(&str, &str); 4] = [
    ("status", "status"),
    ("source", "source"),
    ("related_projects", "related"),
    ("superseded_by", "superseded_by"),
];
/// Frontmatter keys for a note's classification.
const CLASSIFICATION_KEYS: [(&str, &str); 3] = [
    ("role", "role"),
    ("scope", "scope"),
    ("references", "references"),
];
/// How many handoffs and records the dashboard shows.
const EARLIER_HANDOFFS: usize = 19;
const RECENT_RECORDS: usize = 12;
/// How many changed files a handoff keeps.
const MAX_CHANGED_FILES: usize = 100;
const MAX_RECORDS_USED: usize = 20;
/// Records found by file alone.
const MAX_NEAR: usize = 20;
const SUPERSEDED: &str = "superseded";
const DECISION_STATUSES: [&str; 3] = ["proposed", "accepted", SUPERSEDED];
const ROLES: [&str; 3] = ["note", "skill", "instruction"];

#[derive(Clone)]
pub struct Records {
    pub vault: Arc<Vault>,
    pub(crate) store: Arc<Store>,
    decision_writes: Arc<Mutex<()>>,
    pub(crate) artifact_writes: Arc<Mutex<()>>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub project_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// Omit to search every project, and the Personal notes the user gives to agents.
    pub project_id: Option<String>,
    /// Words to find. Omit to list every record about `files`.
    #[serde(default)]
    pub query: String,
    /// Files you are working on, relative to the repository root. Records about
    /// them come first. Needs project_id. When omitted, Afterturn uses what
    /// changed in the project's registered checkout.
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteRef {
    pub project_id: String,
    /// Relative note path returned by Afterturn.
    pub path: String,
}

impl NoteRef {
    fn successor(project_id: &str, path: String) -> Outcome<Self> {
        if !matches!(note_path(&path), Ok(NoteKind::Decision)) {
            return Err(Error::Invalid(
                "Use a same-project decision path under decisions/ for the successor.".into(),
            ));
        }
        Ok(Self {
            project_id: project_id.to_owned(),
            path,
        })
    }

    fn skill_reference(project_id: &str, path: &str) -> Outcome<Self> {
        if !matches!(note_path(path), Ok(NoteKind::Note)) {
            return Err(Error::Invalid(
                "Use a same-project note path under notes/ for a skill reference.".into(),
            ));
        }
        Ok(Self {
            project_id: project_id.to_owned(),
            path: path.to_owned(),
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Note,
    Decision,
}
impl NoteKind {
    fn folder(self) -> &'static str {
        match self {
            Self::Note => "notes",
            Self::Decision => "decisions",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteInput {
    pub project_id: String,
    pub kind: NoteKind,
    pub title: String,
    /// Markdown body without frontmatter.
    pub markdown: String,
    /// Omit to create a note. Supply the path returned by note_read to update.
    pub path: Option<String>,
    /// Required on updates. Use the revision returned by note_read.
    pub revision: Option<String>,
    /// Optional decision metadata. Omit on update to leave the existing metadata unchanged.
    pub decision: Option<Decision>,
    /// Optional note classification. Omit on update to preserve it. Set role to note to reset it.
    pub classification: Option<Classification>,
    /// Repository files or folders this record is about, relative to the
    /// repository root. Later work on them brings the record up. Name only the
    /// ones it explains. Omit on update to keep them, or send an empty list to clear them.
    pub files: Option<Vec<String>>,
}

impl NoteInput {
    fn prepare(&mut self, is_registered: impl Fn(&str) -> bool) -> Outcome<()> {
        required(&self.title, "Title", 160)?;
        required(&self.markdown, "Markdown body", 80_000)?;
        if matches!(
            self.markdown.trim_start().lines().next(),
            Some("---" | "+++")
        ) {
            return Err(Error::Invalid(
                "Send only the Markdown body, without a frontmatter block.".into(),
            ));
        }
        if let Some(decision) = &mut self.decision {
            if self.kind != NoteKind::Decision {
                return Err(Error::Invalid(
                    "Decision metadata can only be used on a decision.".into(),
                ));
            }
            decision.prepare(is_registered)?;
        }
        if let Some(files) = &mut self.files {
            related::clean_files(files)?;
        }
        self.prepare_classification()
    }

    fn mask_secrets(&mut self) -> usize {
        let source = self.decision.as_mut().and_then(Decision::source_mut);
        [&mut self.title, &mut self.markdown]
            .into_iter()
            .chain(source)
            .chain(self.files.iter_mut().flatten())
            .map(secrets::mask)
            .sum()
    }

    fn prepare_classification(&mut self) -> Outcome<()> {
        let Some(classification) = &mut self.classification else {
            return Ok(());
        };
        if self.kind != NoteKind::Note {
            return Err(Error::Invalid(
                "Classification can only be used on a note.".into(),
            ));
        }
        classification.prepare()
    }

    fn write_path(&self) -> Outcome<String> {
        match (&self.path, &self.revision) {
            (None, None) => Ok(format!(
                "{}/{}.md",
                self.kind.folder(),
                record_name(&self.title)
            )),
            (Some(path), Some(revision))
                if note_path(path)? == self.kind && !revision.is_empty() =>
            {
                Ok(path.clone())
            }
            _ => Err(Error::Invalid(
                "Updates require a matching note kind, path and revision.".into(),
            )),
        }
    }

    /// Put the given metadata into the frontmatter. Omitted metadata keeps what the file has.
    fn apply_metadata(&self, meta: &mut Mapping) {
        if let Some(decision) = &self.decision {
            set_fields(meta, &DECISION_KEYS, decision);
        }
        if let Some(files) = &self.files {
            put_list(meta, FILES, files);
        }
        if let Some(classification) = &self.classification {
            if classification.role == NoteRole::Note {
                for (_, key) in CLASSIFICATION_KEYS {
                    meta.remove(key);
                }
            } else {
                set_fields(meta, &CLASSIFICATION_KEYS, classification);
            }
        }
    }
}

pub(crate) fn put_list(meta: &mut Mapping, key: &str, items: &[String]) {
    meta.remove(key);
    if !items.is_empty() {
        let items = items.iter().map(|item| Yaml::from(item.as_str())).collect();
        meta.insert(key.into(), Yaml::Sequence(items));
    }
}

/// Replace a group of frontmatter keys with the fields of `value`.
fn set_fields(meta: &mut Mapping, keys: &[(&str, &str)], value: &impl Serialize) {
    let json = serde_json::to_value(value).unwrap_or_default();
    for (field, key) in keys {
        meta.remove(*key);
        let Some(value) = json.get(field) else {
            continue;
        };
        if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        if let Ok(value) = serde_yaml::to_value(value) {
            meta.insert((*key).into(), value);
        }
    }
}

/// Read a group of frontmatter keys back into a typed value. `None` if none are set.
/// `allowed` restricts the value of the first key, so a free-text field of the
/// same name in an older note is not mistaken for metadata.
fn get_fields<T: DeserializeOwned>(
    meta: &Mapping,
    keys: &[(&str, &str)],
    allowed: &[&str],
) -> Option<T> {
    let mut object = serde_json::Map::new();
    for (index, (field, key)) in keys.iter().enumerate() {
        let Some(value) = meta.get(*key) else {
            continue;
        };
        // An editor leaves an emptied property behind without a value.
        if value.is_null() {
            continue;
        }
        if index == 0 && !value.as_str().is_some_and(|v| allowed.contains(&v)) {
            continue;
        }
        if let Ok(value) = serde_json::to_value(value) {
            object.insert((*field).to_owned(), value);
        }
    }
    if object.is_empty() {
        return None;
    }
    serde_json::from_value(Value::Object(object)).ok()
}

#[derive(Debug, Serialize)]
pub struct NoteLink {
    pub path: String,
    pub title: String,
    pub kind: NoteKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    /// Last save through Afterturn. Unknown for older records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// Decision state, when recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// A Personal note the user gives to every session.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

/// Frontmatter key for a Personal note that every session receives.
pub(crate) const SHARED: &str = "give_to_agents";

pub(crate) fn is_shared(doc: &Doc) -> bool {
    doc.meta.get(SHARED).and_then(Yaml::as_bool) == Some(true)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareInput {
    pub path: String,
    pub revision: String,
    pub shared: bool,
}

/// A search result with enough context to choose which record to open.
#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub project_id: String,
    #[serde(flatten)]
    pub link: NoteLink,
    pub excerpt: String,
    /// The file in progress that this record concerns, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near: Option<Near>,
}

/// The recorded state of a decision. None for notes and unclassified decisions.
fn decision_status(doc: &Doc) -> Option<&str> {
    doc.text("status").filter(|status| {
        doc.folder() == NoteKind::Decision.folder() && DECISION_STATUSES.contains(status)
    })
}

impl NoteLink {
    pub(crate) fn from_doc(doc: &Doc) -> Option<Self> {
        let kind = note_path(&doc.path).ok()?;
        let status = decision_status(doc);
        Some(Self {
            superseded_by: doc
                .text("superseded_by")
                .filter(|_| status == Some(SUPERSEDED))
                .map(str::to_owned),
            status: status.map(str::to_owned),
            path: doc.path.clone(),
            title: doc.title.clone(),
            kind,
            classification: read_classification(kind, &doc.meta, &doc.path),
            updated: doc.updated().map(str::to_owned),
            shared: is_shared(doc),
        })
    }

    pub(crate) fn is_superseded(&self) -> bool {
        self.status.as_deref() == Some(SUPERSEDED)
    }

    fn role(&self) -> NoteRole {
        self.classification
            .as_ref()
            .map(|value| value.role)
            .unwrap_or_default()
    }

    fn matches_classification(&self, role: Option<NoteRole>) -> bool {
        self.classification
            .as_ref()
            .is_some_and(|classification| role.is_none_or(|role| classification.role == role))
    }

    pub(crate) fn sort(links: &mut [Self]) {
        links.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.path.cmp(&b.path))
        });
    }
}

#[derive(Debug, Serialize)]
pub struct Note {
    #[serde(flatten)]
    pub link: NoteLink,
    pub markdown: String,
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// Set on a note kept from a handoff's suggestions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// Repository files or folders this record is about.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Demos, pictures and other files that belong to this record. Set when reading.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<ArtifactLink>,
    /// How many likely credentials this save replaced.
    #[serde(skip_serializing_if = "is_zero")]
    pub masked_secrets: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl Note {
    fn from_doc(doc: Doc, kind: NoteKind) -> Self {
        let decision = match kind {
            NoteKind::Decision => get_fields(&doc.meta, &DECISION_KEYS, &DECISION_STATUSES),
            NoteKind::Note => None,
        };
        let classification = read_classification(kind, &doc.meta, &doc.path);
        let updated = doc.updated().map(str::to_owned);
        let origin = Origin::from_doc(&doc);
        let shared = is_shared(&doc);
        let files = doc.list(FILES);
        Self {
            link: NoteLink {
                path: doc.path,
                title: doc.title,
                kind,
                classification,
                updated,
                // A full note carries these in `decision`.
                status: None,
                superseded_by: None,
                shared,
            },
            markdown: doc.body,
            revision: doc.revision,
            decision,
            origin,
            files,
            artifacts: Vec::new(),
            masked_secrets: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    pub command: String,
    pub result: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffInput {
    pub project_id: String,
    pub agent: String,
    pub goal: String,
    pub changes: String,
    /// The last verification as reported by the agent. Omit if none was run.
    pub verification: Option<Verification>,
    pub next_step: String,
    /// Up to three things this session found out that later sessions on the
    /// project will need, such as a constraint, a cause or a working method.
    /// The developer decides which are kept. Omit progress, plans, and what the
    /// code, its documentation or an existing note already says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned: Vec<Learned>,
    /// Paths of the notes and decisions in this project that the session saved
    /// or relied on, as returned by note_save and note_search. This links them
    /// to the files that changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<String>,
}

impl HandoffInput {
    fn mask_secrets(&mut self) -> usize {
        let verification = self
            .verification
            .as_mut()
            .map(|v| [&mut v.command, &mut v.result]);
        let learned = self
            .learned
            .iter_mut()
            .flat_map(|item| [&mut item.title, &mut item.text]);
        [
            &mut self.agent,
            &mut self.goal,
            &mut self.changes,
            &mut self.next_step,
        ]
        .into_iter()
        .chain(verification.into_iter().flatten())
        .chain(learned)
        .map(secrets::mask)
        .sum()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Handoff {
    pub id: String,
    pub recorded_at: DateTime<Utc>,
    #[serde(flatten)]
    pub input: HandoffInput,
    pub observed_git: Option<Snapshot>,
    /// Files Afterturn saw change since the handoff before this one, up to 100.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    /// How many likely credentials this save replaced.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub masked_secrets: usize,
    /// Suggested titles that were left out because the project already has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub already_known: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Latest {
    pub handoff: Option<Handoff>,
    pub current_git: Option<Snapshot>,
    pub ref_state: RefState,
    /// Commits made since the handoff. Absent when nothing moved or the
    /// handoff's commit is not part of the current branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits_since: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct ProjectToday {
    pub project: ProjectSummary,
    pub latest: Latest,
    /// How many handoffs, decisions and notes the project holds.
    pub records: usize,
    /// When something was last saved, by anyone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_saved: Option<DateTime<Utc>>,
    /// The Git checkout on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<std::path::PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct RecentRecord {
    pub project_id: String,
    #[serde(flatten)]
    pub link: NoteLink,
}

/// Where every project stands, for the dashboard's first screen.
#[derive(Debug, Serialize)]
pub struct Today {
    /// The project with the newest handoff comes first.
    pub projects: Vec<ProjectToday>,
    /// What agents suggest keeping, newest first.
    pub suggestions: Vec<Suggestion>,
    pub recent: Vec<RecentRecord>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Skill,
    Mcp,
    Plugin,
}
impl ToolKind {
    fn key(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Mcp => "mcp",
            Self::Plugin => "plugin",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Skill => "Skill",
            Self::Mcp => "MCP",
            Self::Plugin => "Plugin",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolInput {
    pub project_id: String,
    pub kind: ToolKind,
    pub name: String,
    /// HTTP(S) source URL without embedded credentials.
    pub source: String,
    pub usage: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ToolRecord {
    pub id: String,
    #[serde(flatten)]
    pub input: ToolInput,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CurrentDecision {
    pub path: String,
    pub title: String,
    pub status: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectView {
    pub project: ProjectSummary,
    /// The Git checkout on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<std::path::PathBuf>,
    pub latest: Latest,
    /// Handoffs before the latest one, newest first.
    pub earlier: Vec<Handoff>,
    pub notes: Vec<NoteLink>,
    pub local_skills: Vec<NoteLink>,
    pub instructions: Vec<NoteLink>,
    pub tools: Vec<ToolRecord>,
}

impl ProjectView {
    fn from_records(
        project: &Project,
        latest: Latest,
        earlier: Vec<Handoff>,
        notes: Vec<NoteLink>,
        tools: Vec<ToolRecord>,
    ) -> Self {
        let collections = ProjectNotes::from(notes);
        Self {
            project: project.into(),
            checkout: project.repo.clone(),
            latest,
            earlier,
            notes: collections.notes,
            local_skills: collections.local_skills,
            instructions: collections.instructions,
            tools,
        }
    }
}

#[derive(Default)]
struct ProjectNotes {
    notes: Vec<NoteLink>,
    local_skills: Vec<NoteLink>,
    instructions: Vec<NoteLink>,
}

impl From<Vec<NoteLink>> for ProjectNotes {
    fn from(links: Vec<NoteLink>) -> Self {
        let mut result = Self::default();
        for link in links {
            match link.role() {
                NoteRole::Note => result.notes.push(link),
                NoteRole::Skill => result.local_skills.push(link),
                NoteRole::Instruction => result.instructions.push(link),
            }
        }
        let references: HashSet<_> = result
            .local_skills
            .iter()
            .filter_map(|link| link.classification.as_ref())
            .flat_map(|classification| &classification.references)
            .collect();
        result
            .notes
            .retain(|link| link.kind == NoteKind::Decision || !references.contains(&link.path));
        result
    }
}

#[derive(Debug, Serialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub has_repo: bool,
}
impl From<&Project> for ProjectSummary {
    fn from(value: &Project) -> Self {
        Self {
            id: value.id.clone(),
            name: value.name.clone(),
            has_repo: value.repo.is_some(),
        }
    }
}

impl Records {
    pub fn new(vault: Vault, store: Store) -> Self {
        Self {
            vault: Arc::new(vault),
            store: Arc::new(store),
            decision_writes: Arc::new(Mutex::new(())),
            artifact_writes: Arc::new(Mutex::new(())),
        }
    }

    fn project(&self, id: &str) -> Outcome<&Project> {
        self.vault
            .project(id)
            .ok_or_else(|| Error::Missing("Unknown Afterturn project.".into()))
    }

    pub(crate) fn work_project(&self, id: &str) -> Outcome<&Project> {
        let project = self.project(id)?;
        if id == PERSONAL {
            return Err(Error::Invalid("The Personal area holds notes only.".into()));
        }
        Ok(project)
    }

    pub fn projects(&self) -> Vec<ProjectSummary> {
        self.vault.projects().map(ProjectSummary::from).collect()
    }

    /// Matching notes and decisions, best first. Superseded decisions come last.
    ///
    /// Without a project this covers all of them, but only the Personal notes
    /// the user shares with agents.
    pub async fn search(&self, input: Search) -> Outcome<Vec<SearchHit>> {
        if let Some(project) = &input.project_id {
            return self
                .search_project(project, &input.query, input.files)
                .await;
        }
        if !input.files.is_empty() {
            return Err(Error::Invalid(
                "Pass project_id with files. They are relative to one project's repository.".into(),
            ));
        }
        let work: Vec<_> = self.work_ids().collect();
        let mut hits = self.search_in(&work, &input.query)?;
        let personal = self.search_in(&[PERSONAL], &input.query)?;
        hits.extend(personal.into_iter().filter(|hit| hit.link.shared));
        Ok(hits)
    }

    /// One project's records, those about the work in progress further up.
    async fn search_project(
        &self,
        project: &str,
        query: &str,
        mut files: Vec<String>,
    ) -> Outcome<Vec<SearchHit>> {
        self.project(project)?;
        related::clean_files(&mut files)?;
        if query.trim().is_empty() && !files.is_empty() {
            return self.about_files(project, &files);
        }
        let hits = self.search_in(&[project], query)?;
        if files.is_empty() {
            files = self.working_files(project).await;
        }
        Ok(related::rerank(hits, &self.near(project, &files)?))
    }

    fn about_files(&self, project: &str, files: &[String]) -> Outcome<Vec<SearchHit>> {
        let mut near = self.near(project, files)?;
        let mut hits = Vec::new();
        for kind in [NoteKind::Note, NoteKind::Decision] {
            for doc in self.store.list(project, kind.folder())? {
                let (Some(near), Some(link)) = (near.remove(&doc.path), NoteLink::from_doc(&doc))
                else {
                    continue;
                };
                hits.push(SearchHit {
                    project_id: project.to_owned(),
                    link,
                    excerpt: related::opening(&doc),
                    near: Some(near),
                });
            }
        }
        related::by_closeness(&mut hits);
        hits.truncate(MAX_NEAR);
        Ok(hits)
    }

    /// The developer's own search: every project and all of Personal.
    pub fn search_everything(&self, query: &str) -> Outcome<Vec<SearchHit>> {
        let all: Vec<_> = self.vault.projects().map(|p| p.id.as_str()).collect();
        self.search_in(&all, query)
    }

    fn work_ids(&self) -> impl Iterator<Item = &str> {
        self.vault
            .projects()
            .map(|project| project.id.as_str())
            .filter(|id| *id != PERSONAL)
    }

    fn search_in(&self, projects: &[&str], query: &str) -> Outcome<Vec<SearchHit>> {
        for project in projects {
            self.project(project)?;
        }
        required(query, "Search query", 500)?;
        let found = self.store.search(
            projects,
            query.trim(),
            &[NoteKind::Note.folder(), NoteKind::Decision.folder()],
        )?;
        let mut hits: Vec<_> = found
            .into_iter()
            .filter_map(|found| {
                Some(SearchHit {
                    link: NoteLink::from_doc(&found.doc)?,
                    project_id: found.project,
                    excerpt: found.excerpt,
                    near: None,
                })
            })
            .collect();
        // The sort is stable, so each group keeps its ranking.
        hits.sort_by_key(|hit| hit.link.is_superseded());
        Ok(hits)
    }

    pub async fn read(&self, input: NoteRef) -> Outcome<Note> {
        let project = self.project(&input.project_id)?;
        let kind = note_path(&input.path)?;
        let doc = self.store.read(&project.id, &input.path)?;
        Ok(Note {
            artifacts: self.artifacts_of(&project.id, &input.path)?,
            ..Note::from_doc(doc, kind)
        })
    }

    pub async fn save(&self, mut input: NoteInput) -> Outcome<Note> {
        let project = self.project(&input.project_id)?;
        input.prepare(|id| self.vault.project(id).is_some())?;
        let masked_secrets = input.mask_secrets();
        let path = input.write_path()?;
        let _decision_guard = match input.kind {
            NoteKind::Decision => Some(self.decision_writes.lock().await),
            NoteKind::Note => None,
        };
        let mut meta = match &input.revision {
            Some(revision) => {
                let current = self.store.read(&project.id, &path)?;
                if &current.revision != revision {
                    return Err(Error::Conflict);
                }
                current.meta
            }
            None => {
                let mut meta = Mapping::new();
                if let Some(git) = git::observe(project.repo.as_ref()).await {
                    meta.insert(COMMIT.into(), git.commit.into());
                }
                meta
            }
        };
        if let Some(decision) = &input.decision {
            self.validate_successors(&project.id, &path, decision)
                .await?;
        }
        if let Some(classification) = &input.classification {
            self.validate_skill_references(&project.id, classification.references_for(&path)?)
                .await?;
        }
        input.apply_metadata(&mut meta);
        meta.insert(
            UPDATED.into(),
            Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true).into(),
        );
        let doc = self.store.write(
            &project.id,
            &path,
            input.title.trim(),
            &meta,
            &input.markdown,
            input.revision.as_deref(),
        )?;
        Ok(Note {
            masked_secrets,
            ..Note::from_doc(doc, input.kind)
        })
    }

    /// Give a Personal note to every session, or stop giving it.
    pub fn share(&self, project: &str, input: ShareInput) -> Outcome<Note> {
        if project != PERSONAL {
            return Err(Error::Invalid(
                "Only Personal notes can be given to every session.".into(),
            ));
        }
        let kind = note_path(&input.path)?;
        let doc = self.store.read(project, &input.path)?;
        let mut meta = doc.meta.clone();
        meta.remove(SHARED);
        if input.shared {
            meta.insert(SHARED.into(), true.into());
        }
        let doc = self.store.write(
            project,
            &input.path,
            &doc.title,
            &meta,
            &doc.body,
            Some(&input.revision),
        )?;
        Ok(Note::from_doc(doc, kind))
    }

    /// The Personal notes every session receives, by title.
    pub fn shared(&self) -> Outcome<Vec<Arc<Doc>>> {
        let mut shared = Vec::new();
        for kind in [NoteKind::Note, NoteKind::Decision] {
            shared.extend(self.store.list(PERSONAL, kind.folder())?);
        }
        shared.retain(|doc| is_shared(doc));
        shared.sort_by_key(|doc| (doc.title.to_lowercase(), doc.path.clone()));
        Ok(shared)
    }

    async fn validate_skill_references(&self, project: &str, paths: &[String]) -> Outcome<()> {
        for path in paths {
            self.read(NoteRef::skill_reference(project, path)?).await?;
        }
        Ok(())
    }

    async fn validate_successors(
        &self,
        project: &str,
        path: &str,
        decision: &Decision,
    ) -> Outcome<()> {
        let mut chain = SuccessorChain::start(path);
        let mut next = chain.follow(Some(decision))?;
        while let Some(path) = next {
            let note = self.read(NoteRef::successor(project, path)?).await?;
            next = chain.follow(note.decision.as_ref())?;
        }
        Ok(())
    }

    pub async fn save_handoff(&self, mut input: HandoffInput) -> Outcome<Handoff> {
        let project = self.work_project(&input.project_id)?;
        required(&input.agent, "Agent", 100)?;
        required(&input.goal, "Goal", 3000)?;
        required(&input.changes, "Changes", 12_000)?;
        required(&input.next_step, "Next step", 6000)?;
        if let Some(verification) = &input.verification {
            required(&verification.command, "Verification command", 3000)?;
            required(&verification.result, "Verification result", 6000)?;
        }
        learned::check(&input.learned)?;
        self.check_records(&project.id, &mut input.records)?;
        let masked_secrets = input.mask_secrets();
        let previous = self.handoffs(&project.id)?.into_iter().next();
        let changed_files = match project.repo.clone() {
            Some(repo) => {
                let from = previous.and_then(|h| h.observed_git).map(|git| git.commit);
                tokio::task::spawn_blocking(move || git::changed_since(&repo, from.as_deref()))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        let recorded_at = Utc::now();
        let mut handoff = Handoff {
            changed_files: changed_files.into_iter().take(MAX_CHANGED_FILES).collect(),
            id: record_name(&format!(
                "{} {}",
                recorded_at.format("%Y-%m-%d"),
                input.goal
            )),
            recorded_at,
            observed_git: git::observe(project.repo.as_ref()).await,
            input,
            masked_secrets,
            already_known: Vec::new(),
        };
        let title = format!(
            "Handoff · {}",
            handoff.recorded_at.format("%Y-%m-%d %H:%M UTC")
        );
        let mut content = format!(
            "# {title}\n\n## Goal\n\n{}\n\n## Changes\n\n{}\n\n## Agent-reported verification\n\n{}\n\n## Next step\n\n{}\n",
            handoff.input.goal,
            handoff.input.changes,
            handoff
                .input
                .verification
                .as_ref()
                .map(|v| format!("Command: {}\n\n{}", v.command, v.result))
                .unwrap_or_else(|| "Not reported.".into()),
            handoff.input.next_step,
        );
        // The frontmatter is what Afterturn reads. These links are for editors.
        for (index, path) in handoff.input.records.iter().enumerate() {
            let record = self.store.read(&project.id, path)?;
            content.push_str(if index == 0 { "\n## Records\n\n" } else { "" });
            content.push_str(&format!("- {}\n", link_between(path, &record.title)));
        }
        self.store.write(
            &project.id,
            &format!("handoffs/{}.md", handoff.id),
            &title,
            &handoff.frontmatter(),
            &content,
            None,
        )?;
        handoff.already_known = self.suggest(&mut handoff)?;
        Ok(handoff)
    }

    fn check_records(&self, project: &str, paths: &mut Vec<String>) -> Outcome<()> {
        if paths.len() > MAX_RECORDS_USED {
            return Err(Error::Invalid(format!(
                "Name at most {MAX_RECORDS_USED} records."
            )));
        }
        let mut seen = HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        for path in paths {
            note_path(path)?;
            self.store.read(project, path).map_err(|error| match error {
                Error::Missing(_) => Error::Missing(format!(
                    "{path} in records was not found in this project. Leave it out or correct the path."
                )),
                other => other,
            })?;
        }
        Ok(())
    }

    pub async fn latest(&self, id: &str) -> Outcome<Latest> {
        let project = self.project(id)?;
        if id == PERSONAL {
            return Ok(Latest {
                handoff: None,
                current_git: None,
                ref_state: RefState::Unknown,
                commits_since: None,
            });
        }
        let current_git = git::observe(project.repo.as_ref()).await;
        let handoff = self.handoffs(id)?.into_iter().next();
        let ref_state = git::compare(
            handoff.as_ref().and_then(|h| h.observed_git.as_ref()),
            current_git.as_ref(),
        );
        let recorded = handoff.as_ref().and_then(|h| h.observed_git.as_ref());
        let commits_since = match (ref_state, project.repo.clone(), recorded) {
            (RefState::MovedRef, Some(repo), Some(recorded)) => {
                let commit = recorded.commit.clone();
                tokio::task::spawn_blocking(move || git::commits_since(&repo, &commit))
                    .await
                    .ok()
                    .flatten()
                    .map(|commits| commits.len())
            }
            _ => None,
        };
        Ok(Latest {
            handoff,
            current_git,
            ref_state,
            commits_since,
        })
    }

    /// Every handoff of a project, newest first.
    pub(crate) fn handoffs(&self, id: &str) -> Outcome<Vec<Handoff>> {
        let mut handoffs: Vec<_> = self
            .store
            .list(id, "handoffs")?
            .iter()
            .filter_map(|doc| Handoff::from_doc(id, doc))
            .collect();
        handoffs.sort_by(|a, b| (b.recorded_at, &b.id).cmp(&(a.recorded_at, &a.id)));
        Ok(handoffs)
    }

    pub async fn today(&self) -> Outcome<Today> {
        let mut checks = tokio::task::JoinSet::new();
        for project in self.vault.projects().filter(|p| p.id != PERSONAL) {
            let (records, id) = (self.clone(), project.id.clone());
            checks.spawn(async move {
                let notes = records.list_notes(&id).await?;
                let handoffs = records.handoffs(&id)?;
                let count = notes.len() + handoffs.len();
                let last_saved = notes
                    .iter()
                    .filter_map(|link| link.updated.as_deref()?.parse().ok())
                    .chain(handoffs.first().map(|handoff| handoff.recorded_at))
                    .max();
                Ok::<_, Error>(ProjectToday {
                    project: records.project(&id)?.into(),
                    latest: records.latest(&id).await?,
                    records: count,
                    last_saved,
                    checkout: records.project(&id)?.repo.clone(),
                })
            });
        }
        let mut projects = Vec::new();
        while let Some(project) = checks.join_next().await {
            projects.push(project.map_err(|_| Error::Unavailable)??);
        }
        projects.sort_by(|a, b| {
            let at = |p: &ProjectToday| p.latest.handoff.as_ref().map(|h| h.recorded_at);
            at(b)
                .cmp(&at(a))
                .then_with(|| a.project.name.cmp(&b.project.name))
        });
        let mut suggestions = Vec::new();
        for project in &projects {
            suggestions.extend(self.suggestions(&project.project.id)?);
        }
        suggestions.sort_by(|a, b| b.origin.learned_at.cmp(&a.origin.learned_at));
        let mut recent = Vec::new();
        for project in self.vault.projects() {
            recent.extend(
                self.list_notes(&project.id)
                    .await?
                    .into_iter()
                    .filter(|link| link.updated.is_some())
                    .map(|link| RecentRecord {
                        project_id: project.id.clone(),
                        link,
                    }),
            );
        }
        // Afterturn writes UTC times, which sort as text.
        recent.sort_by(|a, b| b.link.updated.cmp(&a.link.updated));
        recent.truncate(RECENT_RECORDS);
        Ok(Today {
            projects,
            suggestions,
            recent,
        })
    }

    pub async fn register_tool(&self, mut input: ToolInput) -> Outcome<ToolRecord> {
        let project = self.work_project(&input.project_id)?;
        required(&input.name, "Tool name", 140)?;
        required(&input.usage, "Usage", 5000)?;
        required(&input.source, "Source URL", 2048)?;
        if !valid_tool_source(&input.source) || !secrets::find(&input.source).is_empty() {
            return Err(Error::Invalid(
                "Use an HTTP(S) source URL without credentials.".into(),
            ));
        }
        secrets::mask(&mut input.name);
        secrets::mask(&mut input.usage);
        let record = ToolRecord {
            id: record_name(&input.name),
            input,
        };
        let title = record.input.name.trim();
        let content = format!(
            "# {title}\n\n{}\n\n{}\n\nSource: {}\n",
            record.input.kind.label(),
            record.input.usage,
            record.input.source
        );
        let mut meta = Mapping::new();
        meta.insert("tool".into(), record.input.kind.key().into());
        meta.insert("source".into(), record.input.source.as_str().into());
        meta.insert("usage".into(), record.input.usage.as_str().into());
        self.store.write(
            &project.id,
            &format!("tools/{}.md", record.id),
            title,
            &meta,
            &content,
            None,
        )?;
        Ok(record)
    }

    pub async fn tools(&self, id: &str) -> Outcome<Vec<ToolRecord>> {
        self.project(id)?;
        if id == PERSONAL {
            return Ok(Vec::new());
        }
        let mut records: Vec<ToolRecord> = self
            .store
            .list(id, "tools")?
            .iter()
            .filter_map(|doc| ToolRecord::from_doc(id, doc))
            .filter(|record| valid_tool_source(&record.input.source))
            .collect();
        records.sort_by(|a, b| {
            a.input
                .name
                .to_lowercase()
                .cmp(&b.input.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(records)
    }

    pub async fn view(&self, id: &str) -> Outcome<ProjectView> {
        let project = self.project(id)?;
        let (latest, notes, tools) =
            tokio::try_join!(self.latest(id), self.list_notes(id), self.tools(id))?;
        let earlier = match id {
            PERSONAL => Vec::new(),
            _ => self
                .handoffs(id)?
                .into_iter()
                .skip(1)
                .take(EARLIER_HANDOFFS)
                .collect(),
        };
        Ok(ProjectView::from_records(
            project, latest, earlier, notes, tools,
        ))
    }

    pub async fn list_notes(&self, id: &str) -> Outcome<Vec<NoteLink>> {
        self.project(id)?;
        let mut combined = Vec::new();
        for kind in [NoteKind::Note, NoteKind::Decision] {
            combined.extend(
                self.store
                    .list(id, kind.folder())?
                    .iter()
                    .filter_map(|doc| NoteLink::from_doc(doc)),
            );
        }
        NoteLink::sort(&mut combined);
        Ok(combined)
    }

    /// Decisions that still apply, accepted ones first. A status that was never
    /// recorded stays unknown.
    pub fn current_decisions(&self, id: &str) -> Outcome<Vec<CurrentDecision>> {
        self.project(id)?;
        let mut decisions: Vec<_> = self
            .store
            .list(id, NoteKind::Decision.folder())?
            .iter()
            .filter_map(|doc| {
                let link = NoteLink::from_doc(doc)?;
                let status = decision_status(doc);
                (status != Some(SUPERSEDED)).then(|| CurrentDecision {
                    path: link.path,
                    title: link.title,
                    status: status.map(str::to_owned),
                })
            })
            .collect();
        decisions.sort_by_key(|decision| {
            (
                decision.status.as_deref() != Some("accepted"),
                decision.title.to_lowercase(),
            )
        });
        Ok(decisions)
    }

    pub async fn local_skills(&self, id: &str) -> Outcome<Vec<NoteLink>> {
        self.project(id)?;
        self.classified_notes(id, NoteRole::Skill).await
    }

    pub async fn instructions(&self, id: &str) -> Outcome<Vec<NoteLink>> {
        self.project(id)?;
        self.classified_notes(id, NoteRole::Instruction).await
    }

    async fn classified_notes(&self, id: &str, role: NoteRole) -> Outcome<Vec<NoteLink>> {
        let mut links: Vec<_> = self
            .store
            .list(id, NoteKind::Note.folder())?
            .iter()
            .filter_map(|doc| NoteLink::from_doc(doc))
            .filter(|link| link.matches_classification(Some(role)))
            .collect();
        NoteLink::sort(&mut links);
        Ok(links)
    }
}

impl Handoff {
    fn frontmatter(&self) -> Mapping {
        let mut meta = Mapping::new();
        let mut put = |key: &str, value: Yaml| {
            meta.insert(key.into(), value);
        };
        put("agent", self.input.agent.as_str().into());
        put(
            "recorded_at",
            self.recorded_at
                .to_rfc3339_opts(SecondsFormat::Micros, true)
                .into(),
        );
        put("goal", self.input.goal.as_str().into());
        put("changes", self.input.changes.as_str().into());
        if let Some(verification) = &self.input.verification {
            put("verification_command", verification.command.as_str().into());
            put("verification_result", verification.result.as_str().into());
        }
        put("next_step", self.input.next_step.as_str().into());
        if let Some(git) = &self.observed_git {
            if let Some(branch) = &git.branch {
                put("git_branch", branch.as_str().into());
            }
            put("git_commit", git.commit.as_str().into());
            put("git_dirty", git.dirty.into());
        }
        put_list(&mut meta, "git_changed", &self.changed_files);
        put_list(&mut meta, "records", &self.input.records);
        meta
    }

    pub(crate) fn from_doc(project: &str, doc: &Doc) -> Option<Self> {
        let text = |key: &str| doc.text(key).map(str::to_owned);
        let parsed = (|| {
            let verification = match (text("verification_command"), text("verification_result")) {
                (Some(command), Some(result)) => Some(Verification { command, result }),
                _ => None,
            };
            let observed_git = text("git_commit").map(|commit| Snapshot {
                branch: text("git_branch"),
                commit,
                dirty: doc
                    .meta
                    .get("git_dirty")
                    .and_then(Yaml::as_bool)
                    .unwrap_or(false),
            });
            Some(Self {
                id: doc.stem().to_owned(),
                recorded_at: DateTime::parse_from_rfc3339(doc.text("recorded_at")?)
                    .ok()?
                    .with_timezone(&Utc),
                input: HandoffInput {
                    project_id: project.to_owned(),
                    agent: text("agent")?,
                    goal: text("goal")?,
                    changes: text("changes")?,
                    verification,
                    next_step: text("next_step")?,
                    learned: Vec::new(),
                    records: doc.list("records"),
                },
                changed_files: doc.list("git_changed"),
                observed_git,
                masked_secrets: 0,
                already_known: Vec::new(),
            })
        })();
        if parsed.is_none() {
            tracing::warn!(
                path = doc.path,
                "Ignoring a handoff without its required fields"
            );
        }
        parsed
    }
}

impl ToolRecord {
    fn from_doc(project: &str, doc: &Doc) -> Option<Self> {
        let kind = match doc.text("tool")? {
            "skill" => ToolKind::Skill,
            "mcp" => ToolKind::Mcp,
            "plugin" => ToolKind::Plugin,
            _ => return None,
        };
        Some(Self {
            id: doc.stem().to_owned(),
            input: ToolInput {
                project_id: project.to_owned(),
                kind,
                name: doc.title.clone(),
                source: doc.text("source")?.to_owned(),
                usage: doc.text("usage")?.to_owned(),
            },
        })
    }
}

pub fn required(input: &str, label: &str, max: usize) -> Outcome<()> {
    if input.trim().is_empty() || input.chars().count() > max || input.contains('\0') {
        return Err(Error::Invalid(format!(
            "{label} must contain 1–{max} characters."
        )));
    }
    Ok(())
}

fn valid_tool_source(value: &str) -> bool {
    Url::parse(value).is_ok_and(|source| {
        matches!(source.scheme(), "http" | "https")
            && source.host_str().is_some()
            && source.username().is_empty()
            && source.password().is_none()
    })
}

pub(crate) fn note_path(path: &str) -> Outcome<NoteKind> {
    let invalid = || {
        Error::Invalid("Use a project-relative Markdown path under notes/ or decisions/.".into())
    };
    let (folder, name) = path.split_once('/').ok_or_else(invalid)?;
    let kind = match folder {
        "notes" => NoteKind::Note,
        "decisions" => NoteKind::Decision,
        _ => return Err(invalid()),
    };
    let stem = name.strip_suffix(".md").ok_or_else(invalid)?;
    if stem.is_empty()
        || stem.starts_with('.')
        || stem.len() > 240
        || stem
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '?' | '#' | '%'))
    {
        return Err(invalid());
    }
    Ok(kind)
}

fn read_classification(kind: NoteKind, meta: &Mapping, path: &str) -> Option<Classification> {
    if kind != NoteKind::Note {
        return None;
    }
    let mut classification: Classification = get_fields(meta, &CLASSIFICATION_KEYS, &ROLES)?;
    classification.prepare().ok()?;
    for reference in classification.references_for(path).ok()? {
        if !matches!(note_path(reference), Ok(NoteKind::Note)) {
            return None;
        }
    }
    Some(classification)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learned::Review;
    use serde_json::json;

    fn doc(path: &str, frontmatter: &str) -> Doc {
        Doc::parse(path, format!("---\n{frontmatter}---\n\nBody\n").as_bytes())
    }

    async fn records() -> (tempfile::TempDir, Records) {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::init(dir.path()).unwrap();
        vault.add_project("demo", "Demo", None).unwrap();
        vault.add_project("svc", "Service", None).unwrap();
        let store = Store::open(
            vault
                .projects()
                .map(|p| (p.id.clone(), vault.folder(&p.id))),
        )
        .unwrap();
        (dir, Records::new(vault, store))
    }

    fn input(value: Value) -> NoteInput {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn note_paths_do_not_allow_project_escape_or_aliases() {
        for path in [
            "other/notes/a.md",
            "notes/../secret.md",
            "/notes/a.md",
            "notes/..md",
            "notes/a%2fb.md",
            "notes/a\\b.md",
        ] {
            assert!(note_path(path).is_err(), "{path}");
        }
        assert_eq!(note_path("notes/Örnek karar.md").unwrap(), NoteKind::Note);
        assert_eq!(note_path("decisions/a.md").unwrap(), NoteKind::Decision);
    }

    #[test]
    fn classification_projection_keeps_every_note_addressable() {
        let docs = [
            doc("notes/reference.md", "title: Reference\n"),
            doc("notes/unrelated.md", "title: Unrelated\n"),
            doc("notes/old.md", "title: Old\nrole: unknown\n"),
            doc("decisions/old.md", "title: Old decision\n"),
            doc(
                "notes/skill.md",
                "role: skill\nreferences: [notes/reference.md]\n",
            ),
            doc(
                "notes/other-skill.md",
                "role: skill\nreferences: [notes/reference.md]\n",
            ),
            doc(
                "notes/instruction.md",
                "role: instruction\nscope: services/api\n",
            ),
        ];
        let links: Vec<_> = docs.iter().filter_map(NoteLink::from_doc).collect();
        assert_eq!(links.len(), docs.len());
        assert!(links[2].classification.is_none());
        let view = ProjectNotes::from(links);
        let paths: Vec<_> = view.notes.iter().map(|note| note.path.as_str()).collect();
        assert_eq!(
            paths,
            ["notes/unrelated.md", "notes/old.md", "decisions/old.md"]
        );
        assert_eq!(view.local_skills.len(), 2);
        assert_eq!(view.instructions.len(), 1);
    }

    #[test]
    fn skill_reference_accepts_only_existing_note_path_shapes() {
        for target in ["other/notes/new.md", "decisions/new.md", "notes/../new.md"] {
            assert!(NoteRef::skill_reference("demo", target).is_err());
        }
        assert!(NoteRef::skill_reference("demo", "notes/new.md").is_ok());
    }

    #[test]
    fn a_free_text_status_is_not_read_as_a_decision_status() {
        let note = Note::from_doc(
            doc(
                "decisions/legacy.md",
                "title: Legacy example\nstatus: old local workflow\n",
            ),
            NoteKind::Decision,
        );
        assert_eq!(
            serde_json::to_value(note).unwrap(),
            json!({
                "kind": "decision",
                "path": "decisions/legacy.md",
                "title": "Legacy example",
                "markdown": "Body\n",
                "revision": revision_of("decisions/legacy.md", "title: Legacy example\nstatus: old local workflow\n"),
            })
        );
    }

    fn revision_of(path: &str, frontmatter: &str) -> String {
        doc(path, frontmatter).revision
    }

    #[test]
    fn rejects_a_successor_outside_the_same_projects_decisions() {
        for target in [
            "other/decisions/new.md",
            "notes/new.md",
            "decisions/../new.md",
        ] {
            assert!(NoteRef::successor("demo", target.into()).is_err());
        }
    }

    #[test]
    fn tool_sources_are_safe_to_display() {
        assert!(valid_tool_source("https://example.test/repo/skill.md"));
        assert!(!valid_tool_source("javascript:alert(1)"));
        assert!(!valid_tool_source("https://user:secret@example.test/"));
    }

    #[tokio::test]
    async fn decision_metadata_is_flat_in_the_file_and_preserved_on_update() -> Outcome<()> {
        let (dir, records) = records().await;
        let saved = records
            .save(input(json!({
                "project_id": "demo", "kind": "decision", "title": "Module boundaries",
                "markdown": "We split the modules.",
                "decision": {"status": "accepted", "source": "docs/a.md @ abc", "related_projects": ["svc"]}
            })))
            .await?;
        let file = std::fs::read_to_string(dir.path().join("projects/demo").join(&saved.link.path))
            .unwrap();
        assert!(file.starts_with("---\ntitle: Module boundaries\nstatus: accepted\nsource: docs/a.md @ abc\nrelated:\n- svc\nupdated: "), "{file}");
        assert!(file.ends_with("\n---\n\nWe split the modules.\n"), "{file}");
        // An editor adds a tag; an update without decision metadata keeps both.
        let edited = file.replacen("related:", "tags:\n- mimari\nrelated:", 1);
        std::fs::write(
            dir.path().join("projects/demo").join(&saved.link.path),
            edited,
        )
        .unwrap();
        let current = records
            .read(NoteRef {
                project_id: "demo".into(),
                path: saved.link.path.clone(),
            })
            .await?;
        assert!(matches!(
            records
                .save(input(json!({
                    "project_id": "demo", "kind": "decision", "title": "x", "markdown": "y",
                    "path": saved.link.path, "revision": saved.revision
                })))
                .await,
            Err(Error::Conflict)
        ));
        let updated = records
            .save(input(json!({
                "project_id": "demo", "kind": "decision", "title": "Module boundaries",
                "markdown": "Revised.", "path": saved.link.path, "revision": current.revision
            })))
            .await?;
        let decision = serde_json::to_value(&updated.decision).unwrap();
        assert_eq!(
            decision,
            json!({"status": "accepted", "source": "docs/a.md @ abc", "related_projects": ["svc"]})
        );
        let file = std::fs::read_to_string(dir.path().join("projects/demo").join(&saved.link.path))
            .unwrap();
        assert!(file.contains("tags:\n- mimari\n"), "{file}");
        Ok(())
    }

    #[tokio::test]
    async fn search_results_show_which_decision_applies() -> Outcome<()> {
        let (dir, records) = records().await;
        let decision = |title: &str| json!({"project_id": "demo", "kind": "decision", "title": title, "markdown": "How retries work."});
        // Its title makes the replaced decision the better text match.
        let old = records.save(input(decision("Retries: retries"))).await?;
        let mut new = decision("Idempotency keys");
        new["decision"] = json!({"status": "accepted"});
        let new = records.save(input(new)).await?;
        let mut replaced = decision("Retries: retries");
        replaced["path"] = json!(old.link.path);
        replaced["revision"] = json!(old.revision);
        replaced["decision"] = json!({"status": "superseded", "superseded_by": new.link.path});
        records.save(input(replaced)).await?;
        let notes = dir.path().join("projects/demo/notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(
            notes.join("by-hand.md"),
            "---\nupdated: soon\nstatus: superseded\n---\n\nAlso about retries.\n",
        )
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;

        let hits = records
            .search(Search {
                project_id: Some("demo".into()),
                query: "retries".into(),
                files: Vec::new(),
            })
            .await?;
        assert_eq!(hits.len(), 3);
        let last = hits.last().unwrap();
        assert_eq!(last.link.path, old.link.path);
        assert_eq!(
            last.link.superseded_by.as_deref(),
            Some(new.link.path.as_str())
        );
        let current = hits
            .iter()
            .find(|hit| hit.link.path == new.link.path)
            .unwrap();
        assert_eq!(current.link.status.as_deref(), Some("accepted"));
        assert_eq!(current.excerpt, "How retries work.");
        assert!(current.link.updated.is_some());
        // A note's own keys are not mistaken for a decision's state or a date.
        let note = hits
            .iter()
            .find(|hit| hit.link.kind == NoteKind::Note)
            .unwrap();
        assert!(note.link.status.is_none() && note.link.updated.is_none());
        // The save time is not searchable text.
        let year = current.link.updated.as_ref().unwrap()[..4].to_owned();
        let by_year = Search {
            project_id: Some("demo".into()),
            query: year,
            files: Vec::new(),
        };
        assert!(records.search(by_year).await?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn classification_reset_removes_its_keys_and_search_finds_notes() -> Outcome<()> {
        let (_dir, records) = records().await;
        let skill = records
            .save(input(json!({
                "project_id": "demo", "kind": "note", "title": "Release skill",
                "markdown": "How we cut a release.",
                "classification": {"role": "skill"}
            })))
            .await?;
        assert_eq!(records.local_skills("demo").await?.len(), 1);
        records
            .save(input(json!({
                "project_id": "demo", "kind": "note", "title": "Release skill",
                "markdown": "How we cut a release.", "path": skill.link.path,
                "revision": skill.revision, "classification": {"role": "note"}
            })))
            .await?;
        assert!(records.local_skills("demo").await?.is_empty());
        let hits = records
            .search(Search {
                project_id: Some("demo".into()),
                query: "release".into(),
                files: Vec::new(),
            })
            .await?;
        assert_eq!(hits.len(), 1);
        assert!(
            records
                .search(Search {
                    project_id: Some("svc".into()),
                    query: "release".into(),
                    files: Vec::new(),
                })
                .await?
                .is_empty()
        );
        Ok(())
    }

    #[tokio::test]
    async fn handoffs_and_tools_round_trip_through_their_files() -> Outcome<()> {
        let (_dir, records) = records().await;
        let handoff: HandoffInput = serde_json::from_value(json!({
            "project_id": "demo", "agent": "codex", "goal": "Ship it", "changes": "Wrote the store",
            "verification": {"command": "cargo test", "result": "ok"}, "next_step": "Merge"
        }))
        .unwrap();
        let first = records.save_handoff(handoff.clone()).await?;
        let second = records.save_handoff(handoff).await?;
        let latest = records.latest("demo").await?;
        let latest = latest.handoff.unwrap();
        assert_eq!(latest.id, second.id);
        assert_ne!(latest.id, first.id);
        assert_eq!(latest.input.verification.unwrap().command, "cargo test");
        records
            .register_tool(serde_json::from_value(json!({
                "project_id": "demo", "kind": "mcp", "name": "Docs", "source": "https://example.test/mcp", "usage": "Look things up"
            })).unwrap())
            .await?;
        let tools = records.tools("demo").await?;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].input.name, "Docs");
        assert!(matches!(tools[0].input.kind, ToolKind::Mcp));
        Ok(())
    }

    #[tokio::test]
    async fn suggestions_become_notes_only_when_kept() -> Outcome<()> {
        let (_dir, records) = records().await;
        let handoff = |learned: Value| -> HandoffInput {
            serde_json::from_value(json!({
                "project_id": "demo", "agent": "codex", "goal": "Ship it", "changes": "Store",
                "next_step": "Merge", "learned": learned
            }))
            .unwrap()
        };
        let item = |title: &str| json!({"title": title, "text": "Seen while testing timeouts."});
        let saved = records
            .save_handoff(handoff(json!([
                item("The provider retries twice"),
                item("Staging has no cache")
            ])))
            .await?;
        assert_eq!(saved.input.learned.len(), 2);
        let find = || {
            records.search(Search {
                project_id: Some("demo".into()),
                query: "timeouts".into(),
                files: Vec::new(),
            })
        };
        assert!(find().await?.is_empty(), "a suggestion was searchable");
        assert!(records.kept("demo")?.is_empty());
        let waiting = records.today().await?.suggestions;
        assert_eq!(waiting[0].title, "The provider retries twice");
        let (keep, discard) = (&waiting[0].id, &waiting[1].id);

        let path = records.review("demo", keep, Review::Keep)?.path.unwrap();
        records.review("demo", keep, Review::Keep)?;
        assert!(records.review("demo", keep, Review::Discard).is_err());
        let hits = find().await?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].link.path, path);
        let note = records
            .read(NoteRef {
                project_id: "demo".into(),
                path: path.clone(),
            })
            .await?;
        assert_eq!(note.origin.unwrap().handoff, saved.id);
        assert_eq!(records.kept("demo")?[0].0, path);

        records.review("demo", discard, Review::Discard)?;
        assert!(records.suggestions("demo")?.is_empty());
        // Neither decision is asked for again.
        let again = records
            .save_handoff(handoff(json!([
                item("the provider retries  twice."),
                item("Staging has no cache")
            ])))
            .await?;
        assert_eq!(again.already_known.len(), 2);
        assert!(records.suggestions("demo")?.is_empty());
        records.review("demo", discard, Review::Restore)?;
        assert_eq!(records.suggestions("demo")?.len(), 1);

        let many = json!(["a", "b", "c", "d"].map(item));
        assert!(records.save_handoff(handoff(many)).await.is_err());
        assert!(records.review("demo", "../notes/x", Review::Keep).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn only_shared_personal_notes_reach_every_project() -> Outcome<()> {
        let (_dir, records) = records().await;
        let save = |project: &str, title: &str| {
            records.save(input(json!({
                "project_id": project, "kind": "note", "title": title, "markdown": "About retries."
            })))
        };
        save("demo", "Demo note").await?;
        save("svc", "Service note").await?;
        let private = save("personal", "Private note").await?;
        let given = save("personal", "Given note").await?;
        let share = |note: &Note, shared| ShareInput {
            path: note.link.path.clone(),
            revision: note.revision.clone(),
            shared,
        };
        assert!(records.share("demo", share(&given, true)).is_err());
        let shared = records.share("personal", share(&given, true))?;
        assert!(shared.link.shared && shared.markdown == given.markdown);

        let everywhere = || Search {
            project_id: None,
            query: "retries".into(),
            files: Vec::new(),
        };
        let titles = |hits: Vec<SearchHit>| {
            let mut titles: Vec<_> = hits.into_iter().map(|hit| hit.link.title).collect();
            titles.sort();
            titles
        };
        assert_eq!(
            titles(records.search(everywhere()).await?),
            ["Demo note", "Given note", "Service note"]
        );
        assert_eq!(records.search_everything("retries")?.len(), 4);
        assert_eq!(records.shared()?.len(), 1);

        // An agent's edit does not change who sees the note.
        for (note, expected) in [(&shared, true), (&private, false)] {
            let saved = records
                .save(input(json!({
                    "project_id": "personal", "kind": "note", "title": note.link.title,
                    "markdown": "Edited.", "path": note.link.path, "revision": note.revision
                })))
                .await?;
            assert_eq!(saved.link.shared, expected);
        }
        Ok(())
    }
}
