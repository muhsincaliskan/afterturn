//! The on-disk record format.
//!
//! A record is a Markdown file with a small YAML frontmatter block that
//! Obsidian and other editors can open:
//!
//! ```markdown
//! ---
//! title: Module boundaries
//! status: accepted
//! related:
//! - billing-api
//! ---
//!
//! Markdown body.
//! ```
//!
//! The folder a file is in decides what it is (see [`super::FOLDERS`]). The
//! frontmatter holds only flat, editor-friendly keys. Keys Afterturn does not
//! manage, such as tags added in an editor, are kept as they are.

use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};

/// Frontmatter key for the time of the last save.
pub const UPDATED: &str = "updated";

/// One Markdown record.
#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    /// Path inside the project, for example `notes/abc.md`.
    pub path: String,
    pub title: String,
    /// Frontmatter, in file order.
    pub meta: Mapping,
    pub body: String,
    /// Content hash of the file. Changes whenever the file changes.
    pub revision: String,
}

impl Doc {
    pub fn folder(&self) -> &str {
        self.path.split_once('/').map_or("", |(folder, _)| folder)
    }

    /// File name without `.md`. Records created by Afterturn use it as their ID.
    pub fn stem(&self) -> &str {
        self.path
            .rsplit_once('/')
            .map_or(self.path.as_str(), |(_, name)| name)
            .trim_end_matches(".md")
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.meta.get(key).and_then(Value::as_str)
    }

    /// A list of texts under a key. Empty when it is missing or something else.
    /// A single text, as an editor may save it, is a list of one.
    pub fn list(&self, key: &str) -> Vec<String> {
        if let Some(text) = self.text(key).filter(|text| !text.is_empty()) {
            return vec![text.to_owned()];
        }
        let items = self.meta.get(key).and_then(Value::as_sequence);
        items
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    }

    /// Parse a file. A file without frontmatter is still a record; its title
    /// comes from the first heading or the file name.
    pub fn parse(path: &str, bytes: &[u8]) -> Self {
        let revision = revision(bytes);
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let (yaml, body) = split_frontmatter(text);
        let meta = yaml
            .and_then(|yaml| match serde_yaml::from_str::<Value>(yaml) {
                Ok(Value::Mapping(map)) => Some(map),
                Ok(Value::Null) => Some(Mapping::new()),
                _ => {
                    tracing::warn!(path, "ignoring frontmatter that is not a YAML mapping");
                    None
                }
            })
            .unwrap_or_default();
        let mut doc = Self {
            path: path.to_owned(),
            title: String::new(),
            meta,
            body: body.to_owned(),
            revision,
        };
        doc.title = doc
            .text("title")
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                doc.body
                    .lines()
                    .find_map(|line| line.strip_prefix("# "))
                    .map(|title| title.trim().to_owned())
            })
            .unwrap_or_else(|| doc.stem().to_owned());
        doc
    }

    /// File contents for a record. The title is always the first key.
    pub fn render(title: &str, meta: &Mapping, body: &str) -> String {
        let mut ordered = Mapping::new();
        ordered.insert("title".into(), title.into());
        for (key, value) in meta {
            if key.as_str() != Some("title") {
                ordered.insert(key.clone(), value.clone());
            }
        }
        let yaml = serde_yaml::to_string(&ordered).expect("frontmatter is serializable");
        let body = body.trim_start_matches(['\r', '\n']);
        let newline = if body.ends_with('\n') { "" } else { "\n" };
        format!("---\n{yaml}---\n\n{body}{newline}")
    }

    /// When the record was last saved, if its frontmatter says so: a date, or
    /// a date and time. Not every editor keeps this key current.
    pub fn updated(&self) -> Option<&str> {
        self.text(UPDATED).filter(|text| {
            chrono::DateTime::parse_from_rfc3339(text).is_ok()
                || chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
        })
    }

    /// Frontmatter values other than the title and dates, as searchable text.
    pub fn meta_text(&self) -> String {
        fn walk(value: &Value, out: &mut String) {
            match value {
                Value::String(text) => {
                    out.push_str(text);
                    out.push('\n');
                }
                Value::Sequence(items) => items.iter().for_each(|item| walk(item, out)),
                Value::Mapping(map) => map.values().for_each(|item| walk(item, out)),
                _ => {}
            }
        }
        let mut out = String::new();
        for (key, value) in &self.meta {
            if !matches!(key.as_str(), Some("title" | UPDATED)) {
                walk(value, &mut out);
            }
        }
        out
    }
}

fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let body = &rest[offset + line.len()..];
            let body = body
                .strip_prefix("\r\n")
                .or_else(|| body.strip_prefix('\n'))
                .unwrap_or(body);
            return (Some(&rest[..offset]), body);
        }
        offset += line.len();
    }
    (None, text)
}

pub fn revision(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..10].iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_parse_round_trip() {
        let mut meta = Mapping::new();
        meta.insert("status".into(), "accepted".into());
        meta.insert("title".into(), "ignored".into());
        let body = "Gövde.\n\n---\n\nAyraçtan sonra da metin var.\n";
        let text = Doc::render("Sınır", &meta, body);
        assert!(
            text.starts_with("---\ntitle: Sınır\nstatus: accepted\n---\n\n"),
            "{text}"
        );
        let doc = Doc::parse("decisions/a.md", text.as_bytes());
        assert_eq!(doc.title, "Sınır");
        assert_eq!(doc.body, body);
        assert_eq!(doc.text("status"), Some("accepted"));
        assert_eq!(doc.stem(), "a");
        assert_eq!(doc.folder(), "decisions");
    }

    #[test]
    fn frontmatter_split_handles_crlf_bom_and_missing_blocks() {
        let doc = Doc::parse("notes/a.md", b"---\r\ntitle: T\r\n---\r\nbody\r\n");
        assert_eq!(doc.title, "T");
        assert_eq!(doc.body, "body\r\n");
        let doc = Doc::parse("notes/b.md", "\u{feff}---\ntitle: B\n---\nx".as_bytes());
        assert_eq!(doc.title, "B");
        let doc = Doc::parse("notes/plain.md", b"no frontmatter");
        assert_eq!(doc.title, "plain");
        assert_eq!(doc.body, "no frontmatter");
        let doc = Doc::parse("notes/h.md", b"intro\n# Heading\n");
        assert_eq!(doc.title, "Heading");
        let doc = Doc::parse("notes/x.md", b"---\nnot closed");
        assert_eq!(doc.body, "---\nnot closed");
        let doc = Doc::parse("notes/y.md", b"---\n- a list\n---\nbody");
        assert!(doc.meta.is_empty());
        assert_eq!(doc.body, "body");
    }
}
