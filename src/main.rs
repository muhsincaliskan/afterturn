mod app;
mod artifacts;
mod classification;
mod cloud;
mod decision;
mod doctor;
mod evidence;
mod git;
mod history;
mod home;
mod hooks;
mod http;
mod learned;
mod link;
mod mcp;
mod memory;
mod naming;
mod pack;
mod records;
mod register;
mod related;
mod secrets;
mod service;
mod session;
mod setup;
mod skill;
mod sync;
mod vault;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create an isolated Afterturn vault in an empty directory.
    Init {
        #[arg(long)]
        vault: PathBuf,
    },
    /// Create or select the Git repository that holds your profile and vault.
    Home {
        #[command(subcommand)]
        command: HomeCommand,
    },
    /// Choose which memory agents in the cloud can use.
    Cloud {
        #[command(subcommand)]
        command: CloudCommand,
    },
    /// Write chosen projects, records or skills to one file for another computer.
    Pack {
        /// A whole project, by ID. Repeat for more.
        #[arg(long)]
        project: Vec<String>,
        /// One note or decision, by title or path (billing/decisions/<file>.md). Repeat for more.
        #[arg(long)]
        record: Vec<String>,
        /// One skill, by name. Repeat for more.
        #[arg(long)]
        skill: Vec<String>,
        #[arg(long, default_value = "afterturn-pack.zip")]
        out: PathBuf,
        /// Pack even if a line looks like a password or token.
        #[arg(long)]
        allow_secrets: bool,
    },
    /// Take the context in a pack into this home.
    Unpack {
        file: PathBuf,
        /// Write the files. Without it, only show the plan.
        #[arg(long)]
        apply: bool,
        /// Also replace records and skills that differ here.
        #[arg(long)]
        replace: bool,
    },
    /// Manage the project registry for this vault.
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Link the home's skills and instructions into each agent's folders.
    Link {
        /// Only this agent from afterturn.toml.
        #[arg(long)]
        agent: Option<String>,
        /// Show what would change without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Move an existing file aside instead of skipping it.
        #[arg(long)]
        replace: bool,
    },
    /// Show, or with --apply run, the commands that register MCP servers in each agent.
    Mcp {
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Show, or with --apply write, the hooks that hand sessions over in each agent.
    Hooks {
        #[arg(long)]
        agent: Option<String>,
        /// Take Afterturn's hooks out again.
        #[arg(long)]
        remove: bool,
        #[arg(long)]
        apply: bool,
    },
    /// Answer an agent's hook. Agents run this; `afterturn hooks` sets it up.
    #[command(hide = true)]
    Hook {
        event: session::Event,
        #[arg(long)]
        agent: session::Client,
    },
    /// Commit local changes in the home, pull from the remote and push.
    Sync {
        #[arg(long, short)]
        message: Option<String>,
        /// Commit even if a change looks like it holds a password or token.
        #[arg(long)]
        allow_secrets: bool,
    },
    /// Check that the home, service, sync and each agent's connection work.
    Doctor,
    /// Manage the skill library in the home.
    Skill {
        #[command(subcommand)]
        command: SkillCommand,
    },
    /// Run Afterturn in the background when you log in.
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// Bring notes from another memory tool into an Afterturn project.
    Import {
        #[command(subcommand)]
        command: ImportCommand,
    },
    /// Convert notes still in the Basic Memory era format. The service also does this on read.
    Migrate {
        #[arg(long)]
        vault: Option<PathBuf>,
        /// Write the changes. Without it, only list them.
        #[arg(long)]
        apply: bool,
    },
    /// Start the local dashboard and the Afterturn MCP server.
    Serve {
        /// Vault to serve. Defaults to the vault in this machine's home.
        #[arg(long)]
        vault: Option<PathBuf>,
        /// Defaults to the port in afterturn.toml, or 8765.
        #[arg(long)]
        port: Option<u16>,
        /// Serve the dashboard from this folder instead of the built-in copy.
        #[arg(long, env = "AFTERTURN_WEB_DIST")]
        web_dist: Option<PathBuf>,
        /// Pull the home on start, then commit, pull and push it periodically.
        #[arg(long)]
        sync: bool,
    },
}

#[derive(Subcommand)]
enum ImportCommand {
    /// Copy a Basic Memory project folder into an Afterturn project. The source is not changed.
    BasicMemory {
        /// The Basic Memory project folder, for example ~/basic-memory.
        #[arg(required_unless_present = "from")]
        source: Option<PathBuf>,
        /// Use the folder of this project from ~/.basic-memory/config.json instead.
        #[arg(long, conflicts_with = "source")]
        from: Option<String>,
        /// The Afterturn project that receives the notes.
        #[arg(long)]
        project: String,
        #[arg(long)]
        vault: Option<PathBuf>,
        /// Write the files. Without it, only show the plan.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum HomeCommand {
    /// Create a home in an empty folder (or a fresh clone of an empty repository).
    Init {
        path: PathBuf,
        /// Create this private repository in your GitHub account and sync to it. Needs gh.
        #[arg(long, value_name = "NAME")]
        github: Option<String>,
    },
    /// Use an existing home, for example after cloning it on another computer.
    Use { path: PathBuf },
    /// Show the home this machine uses.
    Show,
}

#[derive(Subcommand)]
enum CloudCommand {
    /// Set up a second private repository that holds only what you choose.
    Init {
        /// URL of an empty private repository.
        #[arg(long, required_unless_present = "github")]
        url: Option<String>,
        /// Create this private repository in your GitHub account instead. Needs gh.
        #[arg(long, value_name = "NAME", conflicts_with = "url")]
        github: Option<String>,
    },
    /// Send these projects to the cloud memory from the next sync on.
    Add {
        #[arg(required = true)]
        projects: Vec<String>,
    },
    /// Stop sending these projects and remove them from the cloud memory.
    Remove {
        #[arg(required = true)]
        projects: Vec<String>,
    },
    /// Show what goes to the cloud.
    Status,
    /// Print the setup script for a Claude Code or Codex cloud environment.
    Setup,
    /// Choose a version of a record that changed here and in the cloud.
    Resolve {
        path: String,
        #[arg(long, value_enum)]
        keep: cloud::Keep,
    },
}

#[derive(Subcommand)]
enum SkillCommand {
    /// List the skills in the home.
    List,
    /// Copy an existing skill folder into the home.
    Import {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Write a skill as a .zip for claude.ai or ChatGPT uploads.
    Export {
        name: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ServiceCommand {
    /// Register and start the background service.
    Install {
        /// Only print what would be written and run.
        #[arg(long)]
        print: bool,
    },
    /// Stop and remove the background service.
    Uninstall,
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Attach an ID and optional Git checkout to the vault.
    Add {
        #[arg(long)]
        vault: Option<PathBuf>,
        id: String,
        #[arg(long)]
        name: Option<String>,
        /// Local checkout. Stored on this machine only.
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// List the projects in this vault.
    List {
        #[arg(long)]
        vault: Option<PathBuf>,
    },
}

/// The vault given on the command line, or the one in this machine's home.
fn vault_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
    match explicit {
        Some(path) => Ok(path),
        None => Ok(home::Home::current()
            .context("Pass --vault, or set up a home first")?
            .vault()),
    }
}

/// The home that contains this vault, if any.
fn home_of(vault: &Path) -> Option<home::Home> {
    let vault = vault.canonicalize().ok()?;
    let home = home::Home::open(vault.parent()?).ok()?;
    (home.vault() == vault).then_some(home)
}

const HISTORY_STAYS: &str = "What was already sent stays in that repository's Git history. To remove it for good, delete the repository on GitHub.";

fn run_cloud(command: CloudCommand) -> Result<()> {
    let home = home::Home::current()?;
    match command {
        CloudCommand::Init { url, github } => {
            let url = match (url, github) {
                (Some(url), _) => url,
                (None, Some(name)) => {
                    ensure!(
                        cloud::Config::load(home.root())?.is_none(),
                        "This home already has a cloud memory. See afterturn cloud status."
                    );
                    cloud::create_private_repo(&name)?
                }
                (None, None) => unreachable!("clap requires one of them"),
            };
            cloud::init(&home, &url)?;
            println!(
                "Cloud memory: {url}\nMake sure this repository is private. Next: choose projects with afterturn cloud add <id>, then run afterturn sync and afterturn cloud setup."
            );
        }
        CloudCommand::Add { projects } => {
            cloud::choose(&home, &projects, true)?;
            println!(
                "{} will go to the cloud memory at the next sync.",
                projects.join(", ")
            );
        }
        CloudCommand::Remove { projects } => {
            cloud::choose(&home, &projects, false)?;
            println!(
                "{} will leave the cloud memory at the next sync. {HISTORY_STAYS}",
                projects.join(", ")
            );
        }
        CloudCommand::Status => {
            let config = cloud::Config::require(home.root())?;
            println!("Cloud memory: {}", config.url);
            let projects: Vec<_> = config.projects.keys().map(String::as_str).collect();
            println!(
                "Projects: {}",
                if projects.is_empty() {
                    "none yet".into()
                } else {
                    projects.join(", ")
                }
            );
            println!("Your instructions and skills");
            println!("Personal notes you give to agents:");
            for title in cloud::personal_titles(&home)? {
                println!("- {title}");
            }
        }
        CloudCommand::Setup => {
            print!(
                "{}",
                cloud::setup_script(&cloud::Config::require(home.root())?)
            );
        }
        CloudCommand::Resolve { path, keep } => {
            cloud::resolve(home.root(), &path, keep)?;
            println!("Settled. Run afterturn sync to carry it out.");
        }
    }
    Ok(())
}

/// Link new skills into the agents that use this home, and say so.
fn print_skill_links(home: &home::Home) -> Result<()> {
    let steps = link::refresh_skills(home)?;
    if steps.is_empty() {
        println!("Run afterturn link to use the home's skills in your agents.");
    } else {
        print_steps(&steps, false);
    }
    Ok(())
}

fn run_unpack(file: &Path, apply: bool, replace: bool) -> Result<()> {
    use pack::Action::*;
    let home = home::Home::current()?;
    let steps = pack::unpack(&home, file, apply, replace)?;
    let count = |action| steps.iter().filter(|step| step.action == action).count();
    for step in &steps {
        let what = match (step.action, apply, replace) {
            (Same, ..) => continue,
            (Add, true, _) => "added",
            (Add, false, _) => "would add",
            (Differs, true, true) => "replaced",
            (Differs, false, true) => "would replace",
            (Differs, _, false) => "differs here, kept",
        };
        println!("{what:<18} {}", step.path);
    }
    println!(
        "{} new, {} different, {} already here.",
        count(Add),
        count(Differs),
        count(Same)
    );
    if count(Differs) > 0 && !replace {
        println!("To take the pack's version of what differs, add --replace.");
    }
    if !apply {
        println!("Nothing was written; run again with --apply.");
        return Ok(());
    }
    if steps.iter().any(|step| step.path.starts_with("skills/")) {
        print_skill_links(&home)?;
    }
    println!("Restart a running service if the pack brought a new project.");
    Ok(())
}

fn print_steps(steps: &[link::Step], dry_run: bool) {
    use link::Outcome::*;
    if steps.is_empty() {
        println!("Nothing to link. Check the agents in afterturn.toml.");
    }
    for step in steps {
        let what = match &step.outcome {
            Unchanged => "up to date".to_owned(),
            Linked if dry_run => "would link".to_owned(),
            Linked => "linked".to_owned(),
            Copied => "copied (symlinks unavailable)".to_owned(),
            Refreshed => "copy refreshed".to_owned(),
            Replaced(aside) => format!("linked; previous moved to {}", aside.display()),
            Skipped(reason) => format!("skipped: {reason}"),
            Removed => "removed (no longer in the home)".to_owned(),
        };
        println!("{:<8} {}  {}", step.agent, step.target.display(), what);
    }
}

/// Run a hook. A problem in Afterturn must never hold up the agent, so it is
/// reported on stderr and the session goes on.
async fn answer_hook(event: session::Event, agent: session::Client) {
    if std::env::var("AFTERTURN_HOOKS").is_ok_and(|value| value == "off") {
        return;
    }
    let answer = async {
        let input = serde_json::from_reader(std::io::stdin().lock())
            .context("Cannot read the hook input")?;
        session::run(&home::Home::current()?, agent, event, &input).await
    };
    let answer = answer.await;
    let _ = session::note_run(agent, answer.as_ref().err());
    match answer {
        Ok(Some(output)) => println!("{output}"),
        Ok(None) => {}
        Err(error) => eprintln!("afterturn hook: {error:#}"),
    }
}

fn main() -> Result<()> {
    if app::opened() {
        return app::run();
    }
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("afterturn=info")),
        )
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Init { vault } => {
            let vault = vault::Vault::init(&vault)?;
            println!("Afterturn vault ready at {}", vault.root().display());
        }
        Command::Home {
            command: HomeCommand::Init { path, github },
        } => {
            let home = home::Home::init(&path)?;
            home.use_here()?;
            if let Some(name) = github {
                let url = cloud::create_private_repo(&name)?;
                home::git(home.root(), &["remote", "add", "origin", &url])?;
                sync::sync(home.root(), None, false)?;
                println!(
                    "Afterturn home ready at {} and synced to {url}\nNext: run afterturn link.",
                    home.root().display()
                );
                return Ok(());
            }
            println!(
                "Afterturn home ready at {}\nNext: add a private remote (git remote add origin <url>), run afterturn sync, then afterturn link.",
                home.root().display()
            );
        }
        Command::Home {
            command: HomeCommand::Use { path },
        } => {
            let home = home::Home::open(&path)?;
            home.use_here()?;
            println!(
                "This machine now uses {}. Run afterturn link to connect your agents.",
                home.root().display()
            );
        }
        Command::Home {
            command: HomeCommand::Show,
        } => {
            let home = home::Home::current()?;
            println!("{}", home.root().display());
        }
        Command::Cloud { command } => run_cloud(command)?,
        Command::Pack {
            project,
            record,
            skill,
            out,
            allow_secrets,
        } => {
            let choice = pack::Choice {
                projects: project,
                records: record,
                skills: skill,
            };
            let packed = pack::pack(&home::Home::current()?, &choice, &out, allow_secrets)?;
            for path in &packed {
                println!("{path}");
            }
            println!(
                "{} files in {}. On the other computer: afterturn unpack <file>",
                packed.len(),
                out.display()
            );
        }
        Command::Unpack {
            file,
            apply,
            replace,
        } => run_unpack(&file, apply, replace)?,
        Command::Link {
            agent,
            dry_run,
            replace,
        } => {
            let home = home::Home::current()?;
            let steps = link::link(&home, agent.as_deref(), link::Options { dry_run, replace })?;
            print_steps(&steps, dry_run);
        }
        Command::Mcp { agent, apply } => {
            let home = home::Home::current()?;
            register::run(&home, agent.as_deref(), apply)?;
        }
        Command::Hooks {
            agent,
            remove,
            apply,
        } => {
            let home = home::Home::current()?;
            let steps = hooks::install(&home, agent.as_deref(), remove, apply)?;
            for step in &steps {
                let what = match (&step.change, apply) {
                    (hooks::Change::Unchanged, _) => "up to date",
                    (hooks::Change::Added, true) => "hooks added",
                    (hooks::Change::Added, false) => "would add hooks",
                    (hooks::Change::Removed, true) => "hooks removed",
                    (hooks::Change::Removed, false) => "would remove hooks",
                };
                println!("{:<8} {}  {what}", step.agent, step.file.display());
            }
            let changed = steps.iter().any(|s| s.change != hooks::Change::Unchanged);
            if changed && !apply {
                println!("Nothing was written; run again with --apply.");
            } else if changed && !remove && steps.iter().any(|s| s.agent == "codex") {
                println!("Codex asks you to review new hooks once: run /hooks in Codex.");
            }
        }
        Command::Hook { event, agent } => answer_hook(event, agent).await,
        Command::Doctor => {
            if !doctor::run() {
                std::process::exit(1);
            }
        }
        Command::Sync {
            message,
            allow_secrets,
        } => {
            let home = home::Home::current()?;
            let report = sync::sync_all(home.root(), message.as_deref(), allow_secrets)?;
            println!(
                "{}{}{}",
                if report.committed {
                    "Committed local changes. "
                } else {
                    "No local changes. "
                },
                if report.pulled {
                    "Pulled changes. "
                } else {
                    ""
                },
                match (report.remote, report.pushed) {
                    (false, _) => "No remote yet: add one with git remote add origin <url>.",
                    (true, true) => "Pushed.",
                    (true, false) => "Up to date with the remote.",
                }
            );
            if let Some((published, taken)) = report.cloud {
                println!("Cloud memory: {published} files updated, {taken} records taken.");
            }
        }
        Command::Skill {
            command: SkillCommand::List,
        } => {
            let home = home::Home::current()?;
            for name in link::list_skills(&home.skills())? {
                println!("{name}");
            }
        }
        Command::Skill {
            command: SkillCommand::Import { path, name },
        } => {
            let home = home::Home::current()?;
            let target = skill::import(&home, &path, name.as_deref())?;
            println!("Imported to {}", target.display());
            print_skill_links(&home)?;
        }
        Command::Skill {
            command: SkillCommand::Export { name, out },
        } => {
            let home = home::Home::current()?;
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{name}.zip")));
            skill::export_zip(&home, &name, &out)?;
            println!("Wrote {}", out.display());
        }
        Command::Import {
            command:
                ImportCommand::BasicMemory {
                    source,
                    from,
                    project,
                    vault,
                    apply,
                },
        } => {
            let vault = vault::Vault::open(&vault_path(vault)?)?;
            ensure!(
                vault.project(&project).is_some(),
                "No project {project} in this vault. Add it with afterturn project add first."
            );
            let source = match (source, from) {
                (Some(source), _) => source,
                (None, Some(name)) => {
                    let projects = memory::import::configured_projects()?;
                    let known = projects.keys().cloned().collect::<Vec<_>>().join(", ");
                    projects.get(&name).cloned().with_context(|| {
                        format!("Basic Memory has no project {name}. Known: {known}")
                    })?
                }
                (None, None) => unreachable!("clap requires a source"),
            };
            let folder = vault.folder(&project);
            let plan = memory::import::plan(&source, &folder)?;
            for step in &plan.steps {
                println!("{:<40} <- {}", step.target, step.source);
            }
            for (path, reason) in &plan.skipped {
                println!("skip {path}: {reason}");
            }
            let summary = format!(
                "{} notes and {} attachments from {} into {project}",
                plan.records(),
                plan.files(),
                source.display()
            );
            if !apply {
                println!("Would import {summary}. Nothing was written; run again with --apply.");
            } else {
                memory::import::apply(&plan, &folder)?;
                println!("Imported {summary}. A running service picks them up within a second.");
            }
        }
        Command::Migrate { vault, apply } => {
            let vault = vault::Vault::open(&vault_path(vault)?)?;
            let mut count = 0;
            for project in vault.projects() {
                let folder = vault.folder(&project.id);
                for path in memory::legacy::pending(&folder) {
                    if apply {
                        let (record_folder, _) = path.split_once('/').unwrap_or_default();
                        memory::legacy::migrate_file(&folder.join(&path), record_folder)?;
                    }
                    println!("{}/{path}", project.id);
                    count += 1;
                }
            }
            match (count, apply) {
                (0, _) => println!("Every note is already in the Afterturn format."),
                (n, true) => println!("Converted {n} notes."),
                (n, false) => println!("{n} notes would be converted. Run again with --apply."),
            }
        }
        Command::Service { command } => {
            let (plan, install, print) = match command {
                ServiceCommand::Install { print } => (service::install_plan()?, true, print),
                ServiceCommand::Uninstall => (service::uninstall_plan()?, false, false),
            };
            if print {
                if let Some((path, body)) = &plan.file {
                    println!("# {}\n{body}", path.display());
                }
                for command in &plan.commands {
                    println!("{}", command.join(" "));
                }
            } else {
                if install {
                    home::Home::current().context("The service serves this machine's home")?;
                }
                service::apply(&plan, install)?;
                println!(
                    "{}",
                    if install {
                        "Afterturn will now start when you log in."
                    } else {
                        "Afterturn service removed."
                    }
                );
            }
        }
        Command::Project {
            command:
                ProjectCommand::Add {
                    vault,
                    id,
                    name,
                    repo,
                },
        } => {
            ensure!(
                id != vault::PERSONAL,
                "Personal is reserved for unscoped notes"
            );
            let mut vault = vault::Vault::open(&vault_path(vault)?)?;
            // Adding a checkout to a synced project on another computer needs no name.
            let name = name
                .or_else(|| vault.project(&id).map(|project| project.name.clone()))
                .unwrap_or_else(|| id.clone());
            vault.add_project(&id, &name, repo)?;
            println!("Project {id} is ready. Restart an already running service to load it.");
        }
        Command::Project {
            command: ProjectCommand::List { vault },
        } => {
            for p in vault::Vault::open(&vault_path(vault)?)?.projects() {
                println!("{}\t{}", p.id, p.name);
            }
        }
        Command::Serve {
            vault,
            port,
            web_dist,
            sync,
        } => {
            let vault_dir = vault_path(vault)?;
            let home = home_of(&vault_dir);
            let sync_status = sync::SharedStatus::default();
            if sync {
                match &home {
                    Some(home) => match sync::sync_and_note(home.root(), &sync_status) {
                        Ok(_) => tracing::info!("home synced"),
                        Err(error) => {
                            tracing::warn!("home sync failed, serving local copy: {error:#}")
                        }
                    },
                    None => {
                        tracing::warn!("--sync needs a vault inside an Afterturn home; not syncing")
                    }
                }
            }
            let port = port
                .or(home.as_ref().map(|h| h.manifest.serve.port))
                .unwrap_or(8765);
            let vault = vault::Vault::open(&vault_dir)?;
            let _service_lock = vault.lock_service()?;
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                .await
                .with_context(|| format!("Cannot listen on the local port {port}"))?;
            let actual_port = listener.local_addr()?.port();
            let store = memory::Store::open(
                vault
                    .projects()
                    .map(|p| (p.id.clone(), vault.folder(&p.id))),
            )?;
            let records = records::Records::new(vault, store);
            let stop = CancellationToken::new();
            let home_root = home.as_ref().map(|home| home.root().to_owned());
            if sync && let Some(home) = home {
                let interval = Duration::from_secs(home.manifest.serve.sync_interval_secs.max(15));
                let root = home.root().to_owned();
                let stop = stop.child_token();
                let status = sync_status.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = stop.cancelled() => break,
                            _ = tokio::time::sleep(interval) => {}
                        }
                        let (root, status) = (root.clone(), status.clone());
                        let run = move || sync::sync_and_note(&root, &status);
                        match tokio::task::spawn_blocking(run).await {
                            Ok(Ok(report)) if report.committed || report.pulled => {
                                tracing::info!(?report, "home synced")
                            }
                            Ok(Ok(_)) => {}
                            Ok(Err(error)) => tracing::warn!("home sync failed: {error:#}"),
                            Err(error) => tracing::warn!("home sync task failed: {error}"),
                        }
                    }
                });
            }
            let app = http::router(
                records,
                sync_status,
                home_root,
                web_dist,
                actual_port,
                stop.child_token(),
            );
            println!("Afterturn at http://127.0.0.1:{actual_port} · MCP at /mcp");
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = tokio::signal::ctrl_c().await;
                    stop.cancel();
                })
                .await?;
        }
    }
    Ok(())
}
