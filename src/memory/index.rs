//! Search indexes over the records.
//!
//! The store keeps an index current as files change and asks it for ranked
//! paths. [`SearchIndex`] is the seam for other ways of searching, such as
//! embeddings or a remote service; [`TextIndex`] is the built-in full-text one.

use super::{Doc, Error, Outcome};
use rusqlite::{Connection, params};
use std::collections::HashMap;

/// One matching record.
#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    pub project: String,
    pub path: String,
    /// A short passage around the match, or the start of the record when only
    /// its title or metadata matched.
    pub excerpt: String,
}

pub trait SearchIndex: Send {
    /// Add a record, or replace the indexed copy of it.
    fn put(&mut self, project: &str, doc: &Doc) -> Outcome<()>;
    fn remove(&mut self, project: &str, path: &str) -> Outcome<()>;
    /// Matching records in the given projects and folders, best first.
    fn search(
        &mut self,
        projects: &[&str],
        query: &str,
        folders: &[&str],
        limit: usize,
    ) -> Outcome<Vec<Hit>>;
}

/// Full-text search with SQLite FTS5 in memory. Words match by prefix and
/// without accents, so `odeme` finds `ödemeler`. Every word must match; if
/// nothing does, any word may.
pub struct TextIndex {
    db: Connection,
    rows: HashMap<(String, String), i64>,
}

impl TextIndex {
    pub fn new() -> Outcome<Self> {
        let db = Connection::open_in_memory().map_err(failed)?;
        db.execute_batch(
            "CREATE VIRTUAL TABLE records USING fts5(
                project UNINDEXED, path UNINDEXED, title, body, meta,
                tokenize = 'unicode61 remove_diacritics 2'
            );",
        )
        .map_err(failed)?;
        Ok(Self {
            db,
            rows: HashMap::new(),
        })
    }

    fn matching(&self, projects: &[&str], expression: &str) -> Outcome<Vec<Hit>> {
        let projects = serde_json::to_string(projects).map_err(|_| Error::Unavailable)?;
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT project, path, snippet(records, 3, '', '', '…', 28) FROM records
                 WHERE records MATCH ?1 AND project IN (SELECT value FROM json_each(?2))
                 ORDER BY bm25(records, 0.0, 0.0, 4.0, 1.0, 2.0)",
            )
            .map_err(failed)?;
        let rows = statement
            .query_map(params![expression, projects], |row| {
                Ok(Hit {
                    project: row.get(0)?,
                    path: row.get(1)?,
                    excerpt: row
                        .get::<_, String>(2)?
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                })
            })
            .map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }
}

impl SearchIndex for TextIndex {
    fn put(&mut self, project: &str, doc: &Doc) -> Outcome<()> {
        self.remove(project, &doc.path)?;
        self.db
            .execute(
                "INSERT INTO records (project, path, title, body, meta) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![project, doc.path, doc.title, doc.body, doc.meta_text()],
            )
            .map_err(failed)?;
        self.rows.insert(
            (project.to_owned(), doc.path.clone()),
            self.db.last_insert_rowid(),
        );
        Ok(())
    }

    fn remove(&mut self, project: &str, path: &str) -> Outcome<()> {
        if let Some(rowid) = self.rows.remove(&(project.to_owned(), path.to_owned())) {
            self.db
                .execute("DELETE FROM records WHERE rowid = ?1", [rowid])
                .map_err(failed)?;
        }
        Ok(())
    }

    fn search(
        &mut self,
        projects: &[&str],
        query: &str,
        folders: &[&str],
        limit: usize,
    ) -> Outcome<Vec<Hit>> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|term| !term.is_empty())
            .map(|term| format!("\"{term}\"*"))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let in_folders = |hits: Vec<Hit>| -> Vec<Hit> {
            hits.into_iter()
                .filter(|hit| {
                    folders.contains(&hit.path.split_once('/').map_or("", |(folder, _)| folder))
                })
                .take(limit)
                .collect()
        };
        let all = in_folders(self.matching(projects, &terms.join(" AND "))?);
        if !all.is_empty() || terms.len() == 1 {
            return Ok(all);
        }
        Ok(in_folders(self.matching(projects, &terms.join(" OR "))?))
    }
}

fn failed(error: rusqlite::Error) -> Error {
    tracing::warn!("search index error: {error}");
    Error::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(path: &str, title: &str, body: &str) -> Doc {
        Doc::parse(
            path,
            Doc::render(title, &Default::default(), body).as_bytes(),
        )
    }

    fn paths(hits: Vec<Hit>) -> Vec<String> {
        hits.into_iter().map(|hit| hit.path).collect()
    }

    #[test]
    fn excerpts_show_the_match_in_context() -> Outcome<()> {
        let mut index = TextIndex::new()?;
        let body = format!(
            "{}\n\nKeep the\n**idempotency** key for a day.\n\n{}",
            "before ".repeat(80),
            "after ".repeat(80)
        );
        index.put("demo", &doc("notes/a.md", "Retries", &body))?;
        let hits = index.search(&["demo"], "idempotency", &["notes"], 40)?;
        assert!(
            hits[0].excerpt.contains("Keep the **idempotency** key"),
            "{hits:?}"
        );
        assert!(hits[0].excerpt.starts_with('…') && hits[0].excerpt.chars().count() < 300);
        // Only the title matches, so the excerpt opens the record.
        let hits = index.search(&["demo"], "retries", &["notes"], 40)?;
        assert!(hits[0].excerpt.starts_with("before before"));
        Ok(())
    }

    #[test]
    fn ranks_title_matches_first_and_scopes_by_project_and_folder() -> Outcome<()> {
        let mut index = TextIndex::new()?;
        index.put(
            "demo",
            &doc("notes/b.md", "Başka", "ödeme burada da geçiyor"),
        )?;
        index.put(
            "demo",
            &doc("notes/a.md", "Ödeme akışı", "Kart doğrulaması"),
        )?;
        index.put("demo", &doc("handoffs/h.md", "Handoff", "odeme"))?;
        index.put("other", &doc("notes/a.md", "Ödeme", "başka proje"))?;
        assert_eq!(
            paths(index.search(&["demo"], "odeme", &["notes", "decisions"], 40)?),
            ["notes/a.md", "notes/b.md"]
        );
        // Prefix match, then any-word fallback.
        assert_eq!(
            paths(index.search(&["demo"], "doğrula hiçyok", &["notes"], 40)?),
            ["notes/a.md"]
        );
        assert!(index.search(&["demo"], "\"*)(", &["notes"], 40)?.is_empty());
        index.remove("demo", "notes/a.md")?;
        assert_eq!(
            paths(index.search(&["demo"], "odeme", &["notes"], 40)?),
            ["notes/b.md"]
        );
        // Replacing a record does not leave its old text behind.
        index.put("demo", &doc("notes/b.md", "Başka", "yeni metin"))?;
        assert!(index.search(&["demo"], "odeme", &["notes"], 40)?.is_empty());
        Ok(())
    }
}
