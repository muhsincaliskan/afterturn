//! Import a Basic Memory project folder into an Afterturn project.
//!
//! Basic Memory keeps notes in nested folders with `type` and `permalink`
//! frontmatter. An Afterturn project keeps flat record folders and attachments
//! under `assets/`. The import is planned first and written only on request,
//! never overwrites a file and never touches the source folder. Each imported
//! record carries `imported_from`, so running the import again skips what
//! already arrived.

use super::{Doc, FOLDERS, is_record_name, legacy};
use anyhow::{Context, Result, bail};
use serde_yaml::{Mapping, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

pub const IMPORTED_FROM: &str = "imported_from";
const ASSETS: &str = "assets";

/// One file the import would write, as a path inside the project.
pub struct Step {
    pub source: String,
    pub target: String,
    write: Write_,
}

enum Write_ {
    Record(String),
    Copy(PathBuf),
}

#[derive(Default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Source path and the reason it is left out.
    pub skipped: Vec<(String, String)>,
}

impl Plan {
    pub fn records(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s.write, Write_::Record(_)))
            .count()
    }

    pub fn files(&self) -> usize {
        self.steps.len() - self.records()
    }
}

/// Work out what importing `source` into the project folder `project` would write.
pub fn plan(source: &Path, project: &Path) -> Result<Plan> {
    let source = source
        .canonicalize()
        .with_context(|| format!("Cannot open {}", source.display()))?;
    if !source.is_dir() {
        bail!("{} is not a folder", source.display());
    }
    let project_real = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    if project_real.starts_with(&source) || source.starts_with(&project_real) {
        bail!("The Basic Memory folder and the Afterturn project must not contain each other");
    }
    let mut plan = Plan::default();
    let mut notes = Vec::new();
    let mut files = Vec::new();
    walk(&source, &source, &mut notes, &mut files, &mut plan.skipped)?;

    let mut taken: HashSet<String> = HashSet::new();
    let already = imported(project);

    // Attachments first, so note links can point at where they land.
    let mut moved: HashMap<String, String> = HashMap::new();
    for rel in files {
        let target = format!("{ASSETS}/{rel}");
        let dest = project.join(&target);
        if dest.exists() {
            let same = fs::read(&dest).ok() == fs::read(source.join(&rel)).ok();
            if same {
                moved.insert(rel.clone(), target);
                plan.skipped.push((rel, "already in the project".into()));
            } else {
                plan.skipped
                    .push((rel, format!("{target} already exists with other content")));
            }
            continue;
        }
        moved.insert(rel.clone(), target.clone());
        taken.insert(target.clone());
        plan.steps.push(Step {
            source: rel.clone(),
            target,
            write: Write_::Copy(source.join(&rel)),
        });
    }

    for rel in notes {
        if already.contains(&rel) {
            plan.skipped.push((rel, "imported earlier".into()));
            continue;
        }
        let bytes = fs::read(source.join(&rel))?;
        let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
        let doc = Doc::parse(&format!("notes/{name}"), &bytes);
        let folder = folder_for(&rel, &doc.meta);
        let mut meta = legacy::convert(folder, &doc.meta).unwrap_or_else(|| doc.meta.clone());
        meta.remove("title");
        meta.insert(IMPORTED_FROM.into(), Value::String(rel.clone()));
        let body = relink(&doc.body, &rel, &moved);
        let target = free_name(project, folder, &name, &mut taken);
        plan.steps.push(Step {
            source: rel,
            target,
            write: Write_::Record(Doc::render(&doc.title, &meta, &body)),
        });
    }
    plan.steps.sort_by(|a, b| a.target.cmp(&b.target));
    plan.skipped.sort();
    Ok(plan)
}

/// Write a planned import. Existing files are never replaced.
pub fn apply(plan: &Plan, project: &Path) -> Result<()> {
    for step in &plan.steps {
        let dest = project.join(&step.target);
        let dir = dest.parent().context("import target has a folder")?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        match &step.write {
            Write_::Record(text) => tmp.write_all(text.as_bytes())?,
            Write_::Copy(from) => {
                let mut file = fs::File::open(from)?;
                std::io::copy(&mut file, &mut tmp)?;
            }
        }
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&dest)
            .with_context(|| format!("{} appeared during the import", step.target))?;
    }
    Ok(())
}

/// The folders Basic Memory lists in `~/.basic-memory/config.json`, by project name.
pub fn configured_projects() -> Result<BTreeMap<String, PathBuf>> {
    let file = dirs::home_dir()
        .context("Cannot find the home folder")?
        .join(".basic-memory/config.json");
    let text =
        fs::read_to_string(&file).with_context(|| format!("Cannot read {}", file.display()))?;
    let config: serde_json::Value = serde_json::from_str(&text)?;
    let mut out = BTreeMap::new();
    if let Some(projects) = config.get("projects").and_then(|p| p.as_object()) {
        for (name, path) in projects {
            // Basic Memory has stored either a plain path or an object with one.
            let path = path
                .as_str()
                .or_else(|| path.get("path").and_then(|p| p.as_str()));
            if let Some(path) = path {
                out.insert(name.clone(), PathBuf::from(path));
            }
        }
    }
    Ok(out)
}

fn walk(
    root: &Path,
    dir: &Path,
    notes: &mut Vec<String>,
    files: &mut Vec<String>,
    skipped: &mut Vec<(String, String)>,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // Hidden folders hold indexes and editor state (.basic-memory, .obsidian, .git).
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(root)?
            .components()
            .filter_map(|c| match c {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            skipped.push((rel, "symbolic link".into()));
        } else if kind.is_dir() {
            walk(root, &path, notes, files, skipped)?;
        } else if name.ends_with(".md") {
            if is_record_name(name) {
                notes.push(rel);
            } else {
                skipped.push((rel, "unusable file name".into()));
            }
        } else if name.chars().any(char::is_control) {
            skipped.push((rel, "unusable file name".into()));
        } else {
            files.push(rel);
        }
    }
    Ok(())
}

/// Record folder for a note: an Afterturn folder it already sits in, else by its type.
fn folder_for(rel: &str, meta: &Mapping) -> &'static str {
    let top = rel.split('/').next().unwrap_or_default();
    if rel.contains('/')
        // A card needs a file in the project's repository, which an import cannot name.
        && top != crate::artifacts::FOLDER
        && let Some(folder) = FOLDERS.iter().find(|f| **f == top)
    {
        return folder;
    }
    let decision = meta.get("type").and_then(Value::as_str) == Some("decision")
        || meta.contains_key("afterturn_decision");
    if decision { "decisions" } else { "notes" }
}

/// Source paths already imported into this project.
fn imported(project: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    for folder in FOLDERS {
        let Ok(entries) = fs::read_dir(project.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(bytes) = fs::read(entry.path()) else {
                continue;
            };
            let doc = Doc::parse("notes/x.md", &bytes);
            if let Some(from) = doc.text(IMPORTED_FROM) {
                out.insert(from.to_owned());
            }
        }
    }
    out
}

fn free_name(project: &Path, folder: &str, name: &str, taken: &mut HashSet<String>) -> String {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let mut n = 1;
    loop {
        let candidate = if n == 1 {
            format!("{folder}/{stem}.md")
        } else {
            format!("{folder}/{stem}-{n}.md")
        };
        if !taken.contains(&candidate) && !project.join(&candidate).exists() {
            taken.insert(candidate.clone());
            return candidate;
        }
        n += 1;
    }
}

/// Point relative Markdown links at attachments to their new place under assets/.
/// Wikilinks and web links are left alone; Obsidian resolves wikilinks by name.
fn relink(body: &str, note: &str, moved: &HashMap<String, String>) -> String {
    let base: Vec<&str> = note.split('/').collect();
    let base = &base[..base.len() - 1];
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find("](") {
        let (head, tail) = rest.split_at(at + 2);
        out.push_str(head);
        let Some(end) = tail.find(')') else {
            rest = tail;
            continue;
        };
        let raw = &tail[..end];
        let (link, title) = match raw.find(" \"") {
            Some(i) => (&raw[..i], &raw[i..]),
            None => (raw, ""),
        };
        let bare = link.trim_start_matches('<').trim_end_matches('>');
        let target = resolve(base, &bare.replace("%20", " ")).and_then(|p| moved.get(&p));
        match target {
            Some(target) => {
                out.push_str("../");
                out.push_str(&target.replace(' ', "%20"));
                out.push_str(title);
            }
            None => out.push_str(raw),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn resolve(base: &[&str], link: &str) -> Option<String> {
    if link.is_empty() || link.contains("://") || link.starts_with(['#', '/']) || link.contains(':')
    {
        return None;
    }
    let link = link.split(['#', '?']).next()?;
    let mut parts: Vec<&str> = base.to_vec();
    for part in link.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn plans_then_imports_notes_decisions_and_attachments() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("basic-memory");
        let project = dir.path().join("vault/projects/demo");
        fs::create_dir_all(&project)?;
        write(
            &source.join("work/retries.md"),
            "---\ntitle: Retry policy\ntype: note\npermalink: work/retries\ntags:\n- payments\n---\n\nSee ![flow](img/flow.png) and [[Billing]].\n",
        );
        write(
            &source.join("decisions/queue.md"),
            "---\ntitle: Use a queue\ntype: decision\n---\n\nBecause.\n",
        );
        write(&source.join("work/img/flow.png"), "png");
        write(&source.join(".basic-memory/index.db"), "skip");
        write(
            &project.join("notes/retries.md"),
            "---\ntitle: Mine\n---\n\nKeep.\n",
        );

        let plan = plan(&source, &project)?;
        let targets: Vec<_> = plan.steps.iter().map(|s| s.target.as_str()).collect();
        assert_eq!(
            targets,
            [
                "assets/work/img/flow.png",
                "decisions/queue.md",
                "notes/retries-2.md"
            ]
        );
        assert!(
            !project.join("decisions").exists(),
            "planning writes nothing"
        );

        apply(&plan, &project)?;
        let note = fs::read_to_string(project.join("notes/retries-2.md"))?;
        assert!(
            note.starts_with("---\ntitle: Retry policy\ntags:\n- payments\n"),
            "{note}"
        );
        assert!(note.contains("imported_from: work/retries.md"));
        assert!(!note.contains("permalink") && !note.contains("type:"));
        assert!(note.contains("![flow](../assets/work/img/flow.png) and [[Billing]]."));
        assert_eq!(
            fs::read_to_string(project.join("notes/retries.md"))?,
            "---\ntitle: Mine\n---\n\nKeep.\n"
        );
        let decision = fs::read_to_string(project.join("decisions/queue.md"))?;
        assert!(
            decision.starts_with("---\ntitle: Use a queue\nimported_from:"),
            "{decision}"
        );
        assert_eq!(
            fs::read_to_string(project.join("assets/work/img/flow.png"))?,
            "png"
        );
        assert!(source.join("work/retries.md").exists(), "source untouched");

        let again = super::plan(&source, &project)?;
        assert!(again.steps.is_empty());
        assert_eq!(again.skipped.len(), 3);
        Ok(())
    }

    #[test]
    fn an_old_afterturn_project_keeps_its_record_folders_and_metadata() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("old");
        let project = dir.path().join("new");
        fs::create_dir_all(&project)?;
        write(
            &source.join("decisions/a.md"),
            "---\ntitle: A\ntype: note\nafterturn_decision:\n  status: accepted\n---\n\nWhy.\n",
        );
        write(
            &source.join("handoffs/h.md"),
            "---\ntitle: H\nafterturn:\n  agent: Codex\n  goal: Ship\n---\n\nDone.\n",
        );
        let plan = plan(&source, &project)?;
        apply(&plan, &project)?;
        let decision = fs::read_to_string(project.join("decisions/a.md"))?;
        assert!(
            decision.contains("status: accepted\n") && !decision.contains("afterturn_decision")
        );
        let handoff = fs::read_to_string(project.join("handoffs/h.md"))?;
        assert!(handoff.contains("agent: Codex\n") && handoff.contains("goal: Ship\n"));
        Ok(())
    }

    #[test]
    fn links_outside_the_source_or_to_the_web_stay_as_written() {
        let moved = HashMap::from([("a/b.png".to_owned(), "assets/a/b.png".to_owned())]);
        let body = "[x](https://e.com/b.png) [y](../../b.png) [z](<b.png> \"t\") [w](b.png#p)";
        assert_eq!(
            relink(body, "a/n.md", &moved),
            "[x](https://e.com/b.png) [y](../../b.png) [z](../assets/a/b.png \"t\") [w](../assets/a/b.png)"
        );
    }
}
