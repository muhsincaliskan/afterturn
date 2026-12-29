//! One-time conversion of notes written while Afterturn ran on Basic Memory.
//!
//! Basic Memory added `type` and `permalink` keys and Afterturn nested its own
//! metadata under `afterturn_decision`, `afterturn_classification` and
//! `afterturn`. The native format keeps flat, editor-friendly keys instead.
//! Conversion rewrites only the frontmatter; the Markdown body is untouched.

use super::Doc;
use anyhow::{Context, Result};
use serde_yaml::{Mapping, Value};
use std::{fs, io::Write, path::Path};

const LEGACY_KEYS: [&str; 5] = [
    "type",
    "permalink",
    "afterturn_decision",
    "afterturn_classification",
    "afterturn",
];

/// Record paths in a project folder that are still in the legacy format.
pub fn pending(project: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for folder in super::FOLDERS {
        let Ok(entries) = fs::read_dir(project.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|n| super::is_record_name(n)) else {
                continue;
            };
            if needs_migration(&entry.path(), folder).unwrap_or(false) {
                out.push(format!("{folder}/{name}"));
            }
        }
    }
    out.sort();
    out
}

/// Whether a record file is still in the legacy format.
pub fn needs_migration(file: &Path, folder: &str) -> Result<bool> {
    let bytes = fs::read(file)?;
    Ok(convert(folder, &Doc::parse("notes/x.md", &bytes).meta).is_some())
}

/// Convert one file if it is in the legacy format. Returns whether it changed.
pub fn migrate_file(file: &Path, folder: &str) -> Result<bool> {
    let bytes = fs::read(file)?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let doc = Doc::parse(&format!("{folder}/{name}"), &bytes);
    let Some(meta) = convert(folder, &doc.meta) else {
        return Ok(false);
    };
    let content = Doc::render(&doc.title, &meta, &doc.body);
    let dir = file.parent().context("record file has a folder")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(content.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(file)?;
    Ok(true)
}

/// The native frontmatter for a legacy record, or `None` if it is already native.
pub fn convert(folder: &str, meta: &Mapping) -> Option<Mapping> {
    if !LEGACY_KEYS.iter().any(|key| meta.contains_key(*key)) {
        return None;
    }
    let mut out = Mapping::new();
    for (key, value) in meta {
        if !key.as_str().is_some_and(|k| LEGACY_KEYS.contains(&k)) {
            out.insert(key.clone(), value.clone());
        }
    }
    let nested = |key: &str| meta.get(key).and_then(Value::as_mapping);
    let put = |out: &mut Mapping, key: &str, value: Option<&Value>| {
        if let Some(value) = value.filter(|v| !v.is_null()) {
            // A free-text status from older notes must not collide with a decision status.
            if let Some(old) = out.remove(key)
                && &old != value
            {
                out.insert(format!("legacy_{key}").into(), old);
            }
            out.insert(key.into(), value.clone());
        }
    };
    if let Some(decision) = nested("afterturn_decision") {
        put(&mut out, "status", decision.get("status"));
        put(&mut out, "source", decision.get("source"));
        let related = decision
            .get("related_projects")
            .filter(|v| v.as_sequence().is_some_and(|s| !s.is_empty()));
        put(&mut out, "related", related);
        put(&mut out, "superseded_by", decision.get("superseded_by"));
    }
    if let Some(classification) = nested("afterturn_classification") {
        let role = classification.get("role");
        if role.and_then(Value::as_str) != Some("note") {
            put(&mut out, "role", role);
            put(&mut out, "scope", classification.get("scope"));
            let references = classification
                .get("references")
                .filter(|v| v.as_sequence().is_some_and(|s| !s.is_empty()));
            put(&mut out, "references", references);
        }
    }
    if let Some(record) = nested("afterturn") {
        match folder {
            "handoffs" => {
                for key in ["agent", "recorded_at", "goal", "changes", "next_step"] {
                    put(&mut out, key, record.get(key));
                }
                if let Some(v) = record.get("verification").and_then(Value::as_mapping) {
                    put(&mut out, "verification_command", v.get("command"));
                    put(&mut out, "verification_result", v.get("result"));
                }
                if let Some(git) = record.get("observed_git").and_then(Value::as_mapping) {
                    put(&mut out, "git_branch", git.get("branch"));
                    put(&mut out, "git_commit", git.get("commit"));
                    put(&mut out, "git_dirty", git.get("dirty"));
                }
            }
            "tools" => {
                put(&mut out, "tool", record.get("kind"));
                put(&mut out, "source", record.get("source"));
                put(&mut out, "usage", record.get("usage"));
            }
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Mapping {
        serde_yaml::from_str(text).unwrap()
    }

    #[test]
    fn decision_metadata_is_flattened_and_old_free_text_status_kept() {
        let meta = yaml(
            "title: Boundaries\ntype: decision\npermalink: demo/decisions/a\nstatus: old workflow\ntags: [x]\nafterturn_decision:\n  status: accepted\n  source: docs/a.md @ abc\n  related_projects: [svc]\n",
        );
        let out = convert("decisions", &meta).unwrap();
        assert_eq!(
            out,
            yaml(
                "title: Boundaries\nstatus: accepted\ntags: [x]\nlegacy_status: old workflow\nsource: docs/a.md @ abc\nrelated: [svc]\n"
            )
        );
        assert!(convert("decisions", &out).is_none());
    }

    #[test]
    fn classification_handoff_and_tool_records_are_flattened() {
        let note = yaml(
            "title: S\ntype: note\nafterturn_classification:\n  role: skill\n  references: [notes/r.md]\n",
        );
        assert_eq!(
            convert("notes", &note).unwrap(),
            yaml("title: S\nrole: skill\nreferences: [notes/r.md]\n")
        );
        let reset = yaml("title: S\ntype: note\nafterturn_classification:\n  role: note\n");
        assert_eq!(convert("notes", &reset).unwrap(), yaml("title: S\n"));
        let handoff = yaml(
            "title: H\ntype: afterturn-handoff\nafterturn:\n  id: abc\n  project_id: demo\n  recorded_at: '2026-12-01T10:00:00Z'\n  agent: codex\n  goal: g\n  changes: c\n  verification:\n    command: cargo test\n    result: ok\n  next_step: n\n  observed_git:\n    branch: main\n    commit: deadbeef\n    dirty: false\n",
        );
        assert_eq!(
            convert("handoffs", &handoff).unwrap(),
            yaml(
                "title: H\nagent: codex\nrecorded_at: '2026-12-01T10:00:00Z'\ngoal: g\nchanges: c\nnext_step: n\nverification_command: cargo test\nverification_result: ok\ngit_branch: main\ngit_commit: deadbeef\ngit_dirty: false\n"
            )
        );
        let tool = yaml(
            "title: T\ntype: afterturn-tool\nafterturn:\n  id: x\n  project_id: demo\n  kind: mcp\n  name: T\n  source: https://example.test\n  usage: u\n",
        );
        assert_eq!(
            convert("tools", &tool).unwrap(),
            yaml("title: T\ntool: mcp\nsource: https://example.test\nusage: u\n")
        );
    }

    #[test]
    fn migrate_rewrites_only_frontmatter() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.md");
        fs::write(
            &file,
            "---\ntitle: A\ntype: decision\npermalink: x/a\n---\n\nBody stays.\n",
        )?;
        assert!(migrate_file(&file, "decisions")?);
        assert_eq!(
            fs::read_to_string(&file)?,
            "---\ntitle: A\n---\n\nBody stays.\n"
        );
        assert!(!migrate_file(&file, "decisions")?);
        Ok(())
    }
}
