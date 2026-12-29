use crate::{records::note_path, vault::Vault};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const ASSETS: &str = "assets";
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_BYTES.div_ceil(3) * 4;
const MCP_ENVELOPE_BYTES: usize = 64 * 1024;
pub const MAX_MCP_REQUEST_BYTES: usize = MAX_ENCODED_BYTES + MCP_ENVELOPE_BYTES;
const MAX_PATH_BYTES: usize = 1024;
const MAX_COMPONENT_BYTES: usize = 240;
const INVALID_PATH: &str = "Use an attachment path under assets/ in this project.";
const UNSUPPORTED_FORMAT: &str = "Use a PNG, JPEG, GIF, WebP, SVG, or draw.io attachment.";
const INVALID_CONTENT: &str = "The attachment contents do not match its file extension.";
const INVALID_XML: &str =
    "Use UTF-8 SVG or draw.io XML without a DTD or external entity definitions.";
const INVALID_DATA: &str = "Provide attachment data as standard padded base64.";
const TOO_LARGE: &str = "Attachments must be 8 MiB or smaller.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentRef {
    pub project_id: String,
    /// A project-relative assets/ path, or a Markdown attachment path relative to note_path.
    pub path: String,
    /// Optional project-relative path returned by note_read, used as the base for path.
    pub note_path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentInput {
    pub project_id: String,
    /// Project-relative path under assets/, including its file extension.
    pub path: String,
    /// Original file bytes as standard padded base64, at most 8 MiB before encoding.
    pub data: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Attachment {
    pub bytes: Vec<u8>,
    pub format: AttachmentFormat,
    pub path: PathBuf,
}

impl Attachment {
    pub fn file_name(&self) -> &str {
        self.path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .expect("validated UTF-8 attachment filename")
    }
}

#[derive(Debug, Serialize)]
pub struct AttachmentReceipt {
    pub path: String,
    pub mime_type: &'static str,
    pub size: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentError {
    Invalid(&'static str),
    UnknownProject,
    Missing,
    Exists,
    Unavailable,
}

impl fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid(message) => message,
            Self::UnknownProject => "Unknown Afterturn project.",
            Self::Missing => "Attachment was not found in this project.",
            Self::Exists => "This attachment already exists. Choose a new path.",
            Self::Unavailable => "Could not access the vault attachment.",
        })
    }
}

pub type AttachmentOutcome<T> = Result<T, AttachmentError>;

pub async fn read(vault: Arc<Vault>, input: AttachmentRef) -> AttachmentOutcome<Attachment> {
    tokio::task::spawn_blocking(move || input.read(&vault))
        .await
        .unwrap_or(Err(AttachmentError::Unavailable))
}

pub async fn save(
    vault: Arc<Vault>,
    input: AttachmentInput,
) -> AttachmentOutcome<AttachmentReceipt> {
    tokio::task::spawn_blocking(move || input.save(&vault))
        .await
        .unwrap_or(Err(AttachmentError::Unavailable))
}

impl AttachmentRef {
    fn read(self, vault: &Vault) -> AttachmentOutcome<Attachment> {
        let path = AttachmentPath::from_link(&self.path, self.note_path.as_deref())?;
        let parent = path.parent(vault, &self.project_id, false)?;
        let target = parent.join(path.file_name());
        let metadata = fs::symlink_metadata(&target).map_err(filesystem_error)?;
        if !metadata.is_file() {
            return Err(AttachmentError::Missing);
        }
        check_size(metadata.len())?;
        let file = fs::File::open(&target).map_err(filesystem_error)?;
        if !file.metadata().map_err(filesystem_error)?.is_file()
            || target.canonicalize().map_err(filesystem_error)? != target
        {
            return Err(AttachmentError::Missing);
        }
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(filesystem_error)?;
        check_size(bytes.len() as u64)?;
        path.format.validate(&bytes)?;
        Ok(Attachment {
            bytes,
            format: path.format,
            path: path.path,
        })
    }
}

impl AttachmentInput {
    fn save(self, vault: &Vault) -> AttachmentOutcome<AttachmentReceipt> {
        let path = AttachmentPath::from_link(&self.path, None)?;
        let bytes = decode_data(&self.data)?;
        path.format.validate(&bytes)?;
        let parent = path.parent(vault, &self.project_id, true)?;
        let mut staged = tempfile::NamedTempFile::new_in(&parent).map_err(filesystem_error)?;
        staged.write_all(&bytes).map_err(filesystem_error)?;
        staged.as_file().sync_all().map_err(filesystem_error)?;
        ensure_directory(&parent, false)?;
        staged
            .persist_noclobber(parent.join(path.file_name()))
            .map_err(|error| filesystem_error(error.error))?;
        Ok(AttachmentReceipt {
            path: self.path,
            mime_type: path.format.mime_type(),
            size: bytes.len(),
        })
    }
}

struct AttachmentPath {
    path: PathBuf,
    format: AttachmentFormat,
}

impl AttachmentPath {
    fn from_link(path: &str, note: Option<&str>) -> AttachmentOutcome<Self> {
        if path.len() > MAX_PATH_BYTES
            || path.chars().any(|character| {
                character.is_control() || matches!(character, '\\' | ':' | '?' | '#' | '%')
            })
        {
            return Err(AttachmentError::Invalid(INVALID_PATH));
        }
        let mut parts = Vec::new();
        if let Some(note) = note {
            note_path(note).map_err(|_| AttachmentError::Invalid(INVALID_PATH))?;
            let (parent, _) = note.rsplit_once('/').expect("validated note path");
            parts.extend(parent.split('/'));
        }
        for part in path.split('/') {
            match part {
                "." if note.is_some() => {}
                ".." if note.is_some() && parts.pop().is_some() => {}
                "" | "." | ".." => return Err(AttachmentError::Invalid(INVALID_PATH)),
                _ if part.starts_with('.') || part.len() > MAX_COMPONENT_BYTES => {
                    return Err(AttachmentError::Invalid(INVALID_PATH));
                }
                _ => parts.push(part),
            }
        }
        if !matches!(parts.as_slice(), [ASSETS, _, ..]) {
            return Err(AttachmentError::Invalid(INVALID_PATH));
        }
        let path: PathBuf = parts.into_iter().collect();
        let format = AttachmentFormat::from_path(&path)?;
        Ok(Self { path, format })
    }

    fn parent(&self, vault: &Vault, project: &str, create: bool) -> AttachmentOutcome<PathBuf> {
        let project = vault
            .project(project)
            .ok_or(AttachmentError::UnknownProject)?;
        let mut parent = vault.folder(&project.id);
        ensure_directory(&parent, false)?;
        for component in self.path.parent().expect("attachment parent") {
            parent.push(component);
            ensure_directory(&parent, create)?;
        }
        Ok(parent)
    }

    fn file_name(&self) -> &std::ffi::OsStr {
        self.path.file_name().expect("attachment file name")
    }
}

fn ensure_directory(path: &Path, create: bool) -> AttachmentOutcome<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            match fs::create_dir(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(filesystem_error(error)),
            }
            fs::symlink_metadata(path).map_err(filesystem_error)?
        }
        Err(error) => return Err(filesystem_error(error)),
    };
    if !metadata.is_dir() || path.canonicalize().map_err(filesystem_error)? != path {
        return Err(AttachmentError::Missing);
    }
    Ok(())
}

fn filesystem_error(error: io::Error) -> AttachmentError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => AttachmentError::Missing,
        io::ErrorKind::AlreadyExists => AttachmentError::Exists,
        kind => {
            tracing::warn!(?kind, "Vault attachment I/O failed");
            AttachmentError::Unavailable
        }
    }
}

fn check_size(size: u64) -> AttachmentOutcome<()> {
    if size > MAX_BYTES as u64 {
        return Err(AttachmentError::Invalid(TOO_LARGE));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
    Drawio,
}

impl AttachmentFormat {
    fn from_path(path: &Path) -> AttachmentOutcome<Self> {
        let extension = path
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        match extension.as_str() {
            "png" => Ok(Self::Png),
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "gif" => Ok(Self::Gif),
            "webp" => Ok(Self::Webp),
            "svg" => Ok(Self::Svg),
            "drawio" => Ok(Self::Drawio),
            _ => Err(AttachmentError::Invalid(UNSUPPORTED_FORMAT)),
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Svg => "image/svg+xml",
            Self::Drawio => "application/vnd.jgraph.mxfile",
        }
    }

    fn validate(self, bytes: &[u8]) -> AttachmentOutcome<()> {
        let roots: &[&str] = match self {
            Self::Svg => &["svg"],
            Self::Drawio => &["mxfile", "mxGraphModel"],
            _ => return self.validate_raster(bytes),
        };
        if xml_root(bytes).is_some_and(|root| roots.contains(&root)) {
            return Ok(());
        }
        Err(AttachmentError::Invalid(INVALID_XML))
    }

    fn validate_raster(self, bytes: &[u8]) -> AttachmentOutcome<()> {
        let matches = match self {
            Self::Png => {
                bytes.len() >= 45
                    && bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                    && bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
            }
            Self::Jpeg => {
                bytes.len() > 4
                    && bytes.starts_with(b"\xff\xd8\xff")
                    && bytes.ends_with(b"\xff\xd9")
            }
            Self::Gif => {
                bytes.len() > 13
                    && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
                    && bytes.ends_with(b";")
            }
            Self::Webp => valid_webp(bytes),
            Self::Svg | Self::Drawio => false,
        };
        if !matches {
            return Err(AttachmentError::Invalid(INVALID_CONTENT));
        }
        Ok(())
    }
}

fn xml_root(bytes: &[u8]) -> Option<&str> {
    let document = std::str::from_utf8(bytes).ok()?;
    let document = document.strip_prefix('\u{feff}').unwrap_or(document);
    let start = trim_xml_prefix(document)?.strip_prefix('<')?;
    let name_end = start.find(|ch| xml_whitespace(ch) || matches!(ch, '/' | '>'))?;
    let (qualified_name, tag) = start.split_at(name_end);
    let tag_end = xml_tag_end(tag)?;
    let rest = &tag[tag_end + 1..];
    if tag[..tag_end].ends_with('/') {
        if !trim_xml_prefix(rest)?.is_empty() {
            return None;
        }
    } else {
        let close = trim_xml_suffix(rest)?.strip_suffix('>')?;
        close
            .trim_end_matches(xml_whitespace)
            .strip_suffix(qualified_name)?
            .strip_suffix("</")?;
    }
    match qualified_name.split_once(':') {
        Some((prefix, name)) if !prefix.is_empty() => Some(name),
        _ => Some(qualified_name),
    }
}

fn xml_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n')
}

fn trim_xml_prefix(mut text: &str) -> Option<&str> {
    loop {
        text = text.trim_start_matches(xml_whitespace);
        if let Some(comment) = text.strip_prefix("<!--") {
            text = comment.split_once("-->")?.1;
        } else if let Some(instruction) = text.strip_prefix("<?") {
            text = instruction.split_once("?>")?.1;
        } else {
            return Some(text);
        }
    }
}

fn trim_xml_suffix(mut text: &str) -> Option<&str> {
    loop {
        text = text.trim_end_matches(xml_whitespace);
        if let Some(comment) = text.strip_suffix("-->") {
            text = comment.rsplit_once("<!--")?.0;
        } else if let Some(instruction) = text.strip_suffix("?>") {
            text = instruction.rsplit_once("<?")?.0;
        } else {
            return Some(text);
        }
    }
}

fn xml_tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (Some(expected), found) if expected == found => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Some(index),
            (_, b'<') => return None,
            _ => {}
        }
    }
    None
}

fn valid_webp(bytes: &[u8]) -> bool {
    let [
        b'R',
        b'I',
        b'F',
        b'F',
        a,
        b,
        c,
        d,
        b'W',
        b'E',
        b'B',
        b'P',
        chunk @ ..,
    ] = bytes
    else {
        return false;
    };
    let size = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
    size == bytes.len() - 8
        && matches!(
            chunk,
            [b'V', b'P', b'8', b' ' | b'L' | b'X', _, _, _, _, _, ..]
        )
}

fn decode_data(encoded: &str) -> AttachmentOutcome<Vec<u8>> {
    if encoded.len() > MAX_ENCODED_BYTES {
        return Err(AttachmentError::Invalid(TOO_LARGE));
    }
    let data = encoded.trim_end_matches('=');
    if !matches!(
        (data.len() % 4, encoded.len() - data.len()),
        (0, 0) | (2, 2) | (3, 1)
    ) {
        return Err(AttachmentError::Invalid(INVALID_DATA));
    }
    let size = data.len() * 6 / 8;
    check_size(size as u64)?;
    let mut bytes = Vec::with_capacity(size);
    let mut carry: u16 = 0;
    let mut bits = 0;
    for byte in data.bytes() {
        carry = (carry << 6) | u16::from(base64_digit(byte)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((carry >> bits) as u8);
        }
    }
    if carry & ((1 << bits) - 1) != 0 {
        return Err(AttachmentError::Invalid(INVALID_DATA));
    }
    Ok(bytes)
}

fn base64_digit(byte: u8) -> AttachmentOutcome<u8> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(AttachmentError::Invalid(INVALID_DATA)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_DATA: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a2ioAAAAASUVORK5CYII=";
    const DIAGRAM: &str = "assets/flows/boundary map.PNG";

    fn vault() -> anyhow::Result<(tempfile::TempDir, Vault)> {
        let root = tempfile::tempdir()?;
        let mut vault = Vault::init(root.path())?;
        vault.add_project("demo", "Demo", None)?;
        vault.add_project("other", "Other", None)?;
        Ok((root, vault))
    }

    fn image(
        vault: &Vault,
        project: &str,
        path: &str,
        note: Option<&str>,
    ) -> AttachmentOutcome<Attachment> {
        AttachmentRef {
            project_id: project.into(),
            path: path.into(),
            note_path: note.map(str::to_owned),
        }
        .read(vault)
    }

    fn save_image(vault: &Vault, path: &str, data: &str) -> AttachmentOutcome<AttachmentReceipt> {
        AttachmentInput {
            project_id: "demo".into(),
            path: path.into(),
            data: data.into(),
        }
        .save(vault)
    }

    #[test]
    fn saves_once_and_resolves_same_project_relative_links() -> anyhow::Result<()> {
        let (_root, vault) = vault()?;
        let original = decode_data(PNG_DATA).unwrap();
        let saved = save_image(&vault, DIAGRAM, PNG_DATA).unwrap();
        assert_eq!(saved.path, DIAGRAM);
        assert_eq!(saved.mime_type, "image/png");
        assert_eq!(saved.size, original.len());
        assert_eq!(
            save_image(&vault, DIAGRAM, PNG_DATA).unwrap_err(),
            AttachmentError::Exists
        );
        let loaded = image(
            &vault,
            "demo",
            "../assets/./flows/boundary map.PNG",
            Some("decisions/design.md"),
        )
        .unwrap();
        assert_eq!(loaded.bytes, original);
        assert_eq!(loaded.format.mime_type(), "image/png");
        assert_eq!(image(&vault, "demo", DIAGRAM, None).unwrap(), loaded);
        assert_eq!(
            image(&vault, "other", DIAGRAM, None).unwrap_err(),
            AttachmentError::Missing
        );
        assert_eq!(
            image(&vault, "unknown", DIAGRAM, None).unwrap_err(),
            AttachmentError::UnknownProject
        );
        Ok(())
    }

    #[test]
    fn rejects_paths_outside_assets_and_unsafe_formats() -> anyhow::Result<()> {
        let (_root, vault) = vault()?;
        for (path, note) in [
            ("../assets/a.png", None),
            ("assets/../notes/a.png", None),
            ("assets/a.png", Some("decisions/design.md")),
            ("../../other/assets/a.png", Some("decisions/design.md")),
            ("../assets/a.png", Some("other/decisions/design.md")),
            ("other/assets/a.png", None),
            ("assets\\a.png", None),
            ("assets/%2Fignored.png", None),
            ("assets/.hidden/a.png", None),
            ("https://example.com/a.png", Some("decisions/design.md")),
            ("/assets/a.png", None),
        ] {
            assert_eq!(
                image(&vault, "demo", path, note).unwrap_err(),
                AttachmentError::Invalid(INVALID_PATH),
                "{path}"
            );
        }
        assert_eq!(
            image(&vault, "demo", "assets/diagram.html", None).unwrap_err(),
            AttachmentError::Invalid(UNSUPPORTED_FORMAT)
        );
        assert_eq!(
            save_image(&vault, "assets/diagram.jpg", PNG_DATA).unwrap_err(),
            AttachmentError::Invalid(INVALID_CONTENT)
        );
        assert!(!vault.folder("demo").join(ASSETS).exists());
        Ok(())
    }

    #[test]
    fn preserves_original_svg_and_editable_drawio_bytes() -> anyhow::Result<()> {
        let (_root, vault) = vault()?;
        let svg = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<!-- generated -->\n<svg xmlns=\"http://www.w3.org/2000/svg\"><text>&lt;Örnek&gt;</text></svg>\n<!-- end -->";
        let compressed_drawio =
            r#"<mxfile compressed="true"><diagram id="page">dGVzdA==</diagram></mxfile>"#;
        let model = r#"<mxGraphModel><root><mxCell id="0"/></root></mxGraphModel>"#;
        for (path, original, format) in [
            ("assets/diagram.svg", svg, AttachmentFormat::Svg),
            (
                "assets/source.drawio",
                compressed_drawio,
                AttachmentFormat::Drawio,
            ),
            ("assets/model.drawio", model, AttachmentFormat::Drawio),
        ] {
            use rmcp::model::{PromptMessage, Role};
            let encoded = PromptMessage::new_image(
                Role::Assistant,
                original.as_bytes(),
                format.mime_type(),
                None,
                None,
            );
            let encoded = &encoded.content.as_image().unwrap().data;
            let receipt = save_image(&vault, path, encoded).unwrap();
            assert_eq!(receipt.mime_type, format.mime_type());
            assert_eq!(receipt.size, original.len());
            assert_eq!(
                save_image(&vault, path, encoded).unwrap_err(),
                AttachmentError::Exists
            );
            let attachment = image(&vault, "demo", path, None).unwrap();
            assert_eq!(attachment.format, format);
            assert_eq!(attachment.bytes, original.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn recognizes_xml_roots_without_loading_dtds() {
        for (format, original) in [
            (AttachmentFormat::Svg, "<svgfile/>"),
            (AttachmentFormat::Svg, "<svg><g></svgfile>"),
            (AttachmentFormat::Svg, "<svg><mxfile/>"),
            (AttachmentFormat::Svg, "<html><svg/></html>"),
            (AttachmentFormat::Svg, "<svg><g/></svg><html/>"),
            (AttachmentFormat::Svg, "<svg fake=\"x />"),
            (
                AttachmentFormat::Svg,
                "<!DOCTYPE svg SYSTEM 'https://example.test/dtd'><svg/>",
            ),
            (
                AttachmentFormat::Drawio,
                "<!DOCTYPE mxfile [<!ENTITY example 'payload'>]><mxfile>&example;</mxfile>",
            ),
            (AttachmentFormat::Drawio, "<svg/>"),
        ] {
            assert_eq!(
                format.validate(original.as_bytes()),
                Err(AttachmentError::Invalid(INVALID_XML)),
                "{original}"
            );
        }
        assert!(
            AttachmentFormat::Svg
                .validate(b"<svg:svg xmlns:svg='http://www.w3.org/2000/svg' />")
                .is_ok()
        );
        assert!(
            AttachmentFormat::Svg
                .validate(b"<svg viewBox='0 0 10 10'><g /></svg>")
                .is_ok()
        );
        assert!(
            AttachmentFormat::Drawio
                .validate(b"<?xml version='1.0'?>\n<!--diagram-->\n<mxfile/>")
                .is_ok()
        );
        assert!(
            AttachmentFormat::Drawio
                .validate(b"<mxfile>\xff</mxfile>")
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn never_traverses_symlinked_asset_folders_or_files() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;

        let (_root, vault) = vault()?;
        let other_assets = vault.folder("other").join(ASSETS);
        let demo_assets = vault.folder("demo").join(ASSETS);
        fs::create_dir(&other_assets)?;
        let sibling_file = other_assets.join("diagram.png");
        fs::write(&sibling_file, decode_data(PNG_DATA).unwrap())?;
        symlink(&other_assets, &demo_assets)?;
        assert_eq!(
            image(&vault, "demo", "assets/diagram.png", None).unwrap_err(),
            AttachmentError::Missing
        );
        assert_eq!(
            save_image(&vault, "assets/new.png", PNG_DATA).unwrap_err(),
            AttachmentError::Missing
        );
        assert!(!other_assets.join("new.png").exists());
        fs::remove_file(&demo_assets)?;
        fs::create_dir(&demo_assets)?;
        symlink(&sibling_file, demo_assets.join("diagram.png"))?;
        assert_eq!(
            image(&vault, "demo", "assets/diagram.png", None).unwrap_err(),
            AttachmentError::Missing
        );
        assert_eq!(
            save_image(&vault, "assets/diagram.png", PNG_DATA).unwrap_err(),
            AttachmentError::Exists
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_base64_and_oversized_attachments() -> anyhow::Result<()> {
        let (_root, vault) = vault()?;
        for value in ["TQ", "TR==", "TWF=", "TWFu====", "T Fu", "TWF_"] {
            assert_eq!(
                decode_data(value),
                Err(AttachmentError::Invalid(INVALID_DATA))
            );
        }
        assert_eq!(decode_data("TQ==").unwrap(), b"M");
        assert_eq!(decode_data("TWE=").unwrap(), b"Ma");
        assert_eq!(decode_data("TWFu").unwrap(), b"Man");
        assert_eq!(
            save_image(&vault, DIAGRAM, &"A".repeat(MAX_ENCODED_BYTES + 1)).unwrap_err(),
            AttachmentError::Invalid(TOO_LARGE)
        );
        save_image(&vault, DIAGRAM, PNG_DATA).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(vault.folder("demo").join(DIAGRAM))?
            .set_len((MAX_BYTES + 1) as u64)?;
        assert_eq!(
            image(&vault, "demo", DIAGRAM, None).unwrap_err(),
            AttachmentError::Invalid(TOO_LARGE)
        );
        Ok(())
    }
}
