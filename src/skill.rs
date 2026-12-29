//! Bring existing skills into the home and export them for agents that take uploads.

use crate::{home::Home, link};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Copy a skill folder (with its SKILL.md) into the home's library.
pub fn import(home: &Home, source: &Path, name: Option<&str>) -> Result<PathBuf> {
    let source = source
        .canonicalize()
        .with_context(|| format!("{} not found", source.display()))?;
    let folder = if source.is_file() {
        ensure!(
            source.file_name().is_some_and(|n| n == "SKILL.md"),
            "Import a skill folder or its SKILL.md"
        );
        source.parent().expect("a file has a folder").to_owned()
    } else {
        source
    };
    ensure!(
        folder.join("SKILL.md").is_file(),
        "{} has no SKILL.md",
        folder.display()
    );
    ensure!(
        !folder.starts_with(home.skills()),
        "{} is already in the library",
        folder.display()
    );
    let name = match name {
        Some(name) => name.to_owned(),
        None => folder
            .file_name()
            .context("Skill folder has no name")?
            .to_string_lossy()
            .into_owned(),
    };
    valid_name(&name)?;
    let target = home.skills().join(&name);
    ensure!(
        !target.exists(),
        "A skill named {name} is already in the library"
    );
    link::copy(&folder, &target)?;
    Ok(target)
}

/// Write a skill as a .zip with the skill folder at its root, the format
/// claude.ai and ChatGPT accept for uploaded skills.
pub fn export_zip(home: &Home, name: &str, out: &Path) -> Result<()> {
    valid_name(name)?;
    let folder = home.skills().join(name);
    ensure!(
        folder.join("SKILL.md").is_file(),
        "No skill named {name} in the library"
    );
    let file = fs::File::create(out).with_context(|| format!("Cannot write {}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    add(&mut zip, &folder, Path::new(name), options)?;
    zip.finish()?;
    Ok(())
}

fn add(
    zip: &mut zip::ZipWriter<fs::File>,
    dir: &Path,
    prefix: &Path,
    options: zip::write::SimpleFileOptions,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = prefix.join(&name);
        let entry_name = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add(zip, &entry.path(), &path, options)?;
        } else if kind.is_file() {
            zip.start_file(entry_name, options)?;
            zip.write_all(&fs::read(entry.path())?)?;
        } else {
            bail!(
                "{} is a link; export copies regular files only",
                entry.path().display()
            );
        }
    }
    Ok(())
}

pub fn valid_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b'.')
            && !name.starts_with('.'),
        "Skill names use letters, digits, '-', '_' and '.', for example code-review"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn import_then_export_keeps_the_folder() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("home");
        fs::create_dir_all(root.join("profile/skills"))?;
        fs::write(root.join("afterturn.toml"), "")?;
        let home = Home::open(&root)?;
        let source = dir.path().join("elsewhere/review");
        fs::create_dir_all(source.join("refs"))?;
        fs::write(source.join("SKILL.md"), "---\nname: review\n---\nBody\n")?;
        fs::write(source.join("refs/list.md"), "- one\n")?;

        import(&home, &source.join("SKILL.md"), None)?;
        assert!(
            import(&home, &source, None).is_err(),
            "duplicates are refused"
        );
        assert!(import(&home, &source, Some("../escape")).is_err());

        let out = dir.path().join("review.zip");
        export_zip(&home, "review", &out)?;
        let mut archive = zip::ZipArchive::new(fs::File::open(&out)?)?;
        let mut names: Vec<_> = archive.file_names().map(str::to_owned).collect();
        names.sort();
        assert_eq!(names, ["review/SKILL.md", "review/refs/list.md"]);
        let mut body = String::new();
        archive
            .by_name("review/SKILL.md")?
            .read_to_string(&mut body)?;
        assert!(body.contains("Body"));
        Ok(())
    }
}
