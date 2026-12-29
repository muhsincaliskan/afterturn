use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const PERSONAL: &str = "personal";
/// Synced registry of project IDs and names.
const REGISTRY: &str = ".afterturn/projects.json";
/// Machine-local settings, such as checkout paths. Never synced.
const LOCAL: &str = ".afterturn/local.json";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// Local Git checkout. Older registries stored it here; it now lives in
    /// `.afterturn/local.json` because the path differs on each machine.
    #[serde(default, skip_serializing)]
    pub repo: Option<PathBuf>,
}

#[derive(Default, Deserialize, Serialize)]
struct LocalSettings {
    #[serde(default)]
    repos: BTreeMap<String, PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Vault {
    root: PathBuf,
    projects: BTreeMap<String, Project>,
}

impl Vault {
    pub fn init(path: &Path) -> Result<Self> {
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        if root.join(".afterturn/projects.json").is_file() {
            return Self::open(&root);
        }
        ensure!(
            root.read_dir()?.next().is_none(),
            "Choose an empty directory for your Afterturn vault. Existing notes were not changed."
        );
        fs::create_dir(root.join(".afterturn"))?;
        let mut vault = Self {
            root,
            projects: BTreeMap::new(),
        };
        vault.add_project(PERSONAL, "Personal", None)?;
        Ok(vault)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let root = path
            .canonicalize()
            .context("Vault directory does not exist")?;
        let settings = root.join(".afterturn");
        ensure!(
            settings.canonicalize().ok().as_ref() == Some(&settings),
            "Not an initialized Afterturn vault. Run afterturn init with an empty folder."
        );
        let stored = root.join(REGISTRY);
        let mut projects: BTreeMap<String, Project> = serde_json::from_slice(
            &fs::read(&stored).context("Cannot read the project registry")?,
        )?;
        ensure!(projects.contains_key(PERSONAL), "Missing personal area");
        let local = root.join(LOCAL);
        if local.is_file() {
            let local: LocalSettings = serde_json::from_slice(&fs::read(&local)?)
                .context("Cannot read the machine-local settings")?;
            for (id, repo) in local.repos {
                if let Some(project) = projects.get_mut(&id) {
                    project.repo = Some(repo);
                }
            }
        }
        let vault = Self { root, projects };
        for (id, project) in &vault.projects {
            id_is_valid(id)?;
            ensure!(
                id == &project.id,
                "Project registry has a mismatched identity"
            );
            let folder = vault.folder(id);
            // Git does not keep empty folders, so a fresh clone may lack a project
            // that has no notes yet. Recreate it; never follow a moved one.
            if fs::symlink_metadata(&folder).is_err() {
                fs::create_dir_all(&folder)?;
            }
            ensure!(
                folder.canonicalize().ok().as_ref() == Some(&folder) && folder.is_dir(),
                "Missing or relocated vault folder for {id}"
            );
        }
        Ok(vault)
    }

    pub fn add_project(&mut self, id: &str, name: &str, repo: Option<PathBuf>) -> Result<()> {
        id_is_valid(id)?;
        ensure!(
            !name.trim().is_empty() && name.chars().count() <= 100,
            "Project name must have 1–100 characters"
        );
        let repo = repo
            .map(|path| {
                let path = path.canonicalize().context("Git checkout does not exist")?;
                ensure!(path.is_dir(), "Git checkout must be a directory");
                ensure!(
                    crate::git::snapshot(&path).is_some(),
                    "Git path must be the root of a checkout with a commit"
                );
                Ok::<_, anyhow::Error>(path)
            })
            .transpose()?;
        if let Some(existing) = self.projects.get_mut(id) {
            ensure!(
                existing.name == name.trim(),
                "Project {id} already exists with different settings"
            );
            if repo.is_some() && existing.repo != repo {
                // The checkout path is per machine, so attaching one here is allowed.
                existing.repo = repo;
                return self.save();
            }
            return Ok(());
        }
        let folder = self.folder(id);
        fs::create_dir_all(&folder)?;
        ensure!(
            folder.canonicalize()? == folder,
            "Project folder must not be a symlink"
        );
        self.projects.insert(
            id.to_owned(),
            Project {
                id: id.to_owned(),
                name: name.trim().to_owned(),
                repo,
            },
        );
        self.save()
    }

    fn save(&self) -> Result<()> {
        let local = LocalSettings {
            repos: self
                .projects
                .values()
                .filter_map(|p| Some((p.id.clone(), p.repo.clone()?)))
                .collect(),
        };
        atomic_json(&self.root.join(LOCAL), &local)?;
        atomic_json(&self.root.join(REGISTRY), &self.projects)
    }

    pub fn folder(&self, id: &str) -> PathBuf {
        self.root.join("projects").join(id)
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.projects.get(id)
    }

    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.values()
    }

    pub fn lock_service(&self) -> Result<fs::File> {
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(".afterturn/service.lock"))?;
        lock.try_lock()
            .context("This vault already has a running Afterturn service")?;
        Ok(lock)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Invalid config path")?)?;
    serde_json::to_writer_pretty(&mut tmp, value)?;
    writeln!(&mut tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn id_is_valid(id: &str) -> Result<()> {
    ensure!(
        (1..=48).contains(&id.len())
            && id.starts_with(|c: char| c.is_ascii_lowercase())
            && id.ends_with(|c: char| c.is_ascii_alphanumeric())
            && id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && !id.contains("--"),
        "Project ID must be a lowercase ASCII slug, for example billing-api"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_is_isolated_and_project_ids_are_stable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut vault = Vault::init(dir.path())?;
        vault.add_project("demo", "Demo", None)?;
        vault.add_project("demo", "Demo", None)?;
        assert!(vault.add_project("../other", "Bad", None).is_err());
        assert!(vault.add_project("demo", "Different", None).is_err());
        let loaded = Vault::open(dir.path())?;
        assert_eq!(loaded.projects().count(), 2);
        assert_eq!(loaded.project("demo").unwrap().name, "Demo");
        Ok(())
    }

    #[test]
    fn cannot_adopt_unrelated_notes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("existing.md"), "existing")?;
        assert!(Vault::init(dir.path()).is_err());
        assert_eq!(
            fs::read_to_string(dir.path().join("existing.md"))?,
            "existing"
        );
        Ok(())
    }

    #[test]
    fn checkout_paths_stay_on_this_machine() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let checkout = tempfile::tempdir()?;
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(checkout.path())
                .args(args)
                .output()
                .map(|o| assert!(o.status.success(), "{o:?}"))
        };
        git(&["init", "-q"])?;
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.test",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ])?;
        let mut vault = Vault::init(dir.path())?;
        vault.add_project("demo", "Demo", None)?;
        vault.add_project("demo", "Demo", Some(checkout.path().to_owned()))?;
        let registry = fs::read_to_string(dir.path().join(REGISTRY))?;
        assert!(!registry.contains("repo"), "{registry}");
        let reopened = Vault::open(dir.path())?;
        assert_eq!(
            reopened.project("demo").unwrap().repo.as_deref(),
            Some(checkout.path().canonicalize()?.as_path())
        );
        // A second machine has the registry but not the local file or empty folders.
        fs::remove_file(dir.path().join(LOCAL))?;
        fs::remove_dir(dir.path().join("projects/demo"))?;
        let elsewhere = Vault::open(dir.path())?;
        assert!(elsewhere.project("demo").unwrap().repo.is_none());
        assert!(dir.path().join("projects/demo").is_dir());
        Ok(())
    }

    #[test]
    fn legacy_registry_paths_are_still_read() -> Result<()> {
        let dir = tempfile::tempdir()?;
        Vault::init(dir.path())?;
        fs::create_dir_all(dir.path().join("projects/old"))?;
        fs::write(
            dir.path().join(REGISTRY),
            r#"{"personal":{"id":"personal","name":"Personal"},"old":{"id":"old","name":"Old","repo":"/somewhere"}}"#,
        )?;
        let vault = Vault::open(dir.path())?;
        assert_eq!(
            vault.project("old").unwrap().repo.as_deref(),
            Some(Path::new("/somewhere"))
        );
        Ok(())
    }

    #[test]
    fn one_service_per_vault() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::init(dir.path())?;
        let service = vault.lock_service()?;
        assert!(vault.lock_service().is_err());
        drop(service);
        // A Git process that another test starts at this moment holds a copy of
        // the handle, and with it the lock, until it runs its own program.
        let released = (0..100).any(|_| {
            vault.lock_service().is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(released);
        Ok(())
    }
}
