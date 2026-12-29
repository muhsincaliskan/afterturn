# Afterturn

Pick up where a project left off. Afterturn gives coding agents a shared project memory over MCP and gives you a local Markdown workspace for decisions, instructions, skills, and handoffs.

Afterturn is a single local Rust binary. Its memory layer writes plain Markdown files that Obsidian can open and keeps an in-memory full-text index that is rebuilt from those files at start. The source of truth is the vault, not the dashboard or the index. No Python or other runtime is needed.

## Install

### Mac app

Download `Afterturn-<version>.dmg` from [Releases](https://github.com/muhsincaliskan/afterturn/releases), open it and drag Afterturn to Applications. It runs on Apple silicon and Intel Macs with macOS 11 or later, and needs Git.

The app is not signed with an Apple developer certificate, so macOS blocks the first start. Open **System Settings > Privacy & Security**, scroll down and choose **Open Anyway**. A computer managed by a company may not allow this.

The first time, choose **Start new**, or **Use my repository** if you already have an Afterturn home or made an empty private repository for one. Afterturn then runs in the background, starts when you log in, and opens its **Setup** page, which walks through the private repository and sync, the agents, the first project and a second computer. Opening the app again restarts the service and shows the dashboard. After you replace the app with a newer version, open it once.

In a terminal the same program is `/Applications/Afterturn.app/Contents/MacOS/afterturn`. The Setup page shows its commands with that path. To remove the app, run it with `service uninstall`, then delete it. Your memory stays in `~/afterturn-home`.

### From source

Requires a current stable Rust toolchain, Git, and Node 20.19+ or 22.12+ with npm (only to build the dashboard). Works on macOS, Linux and Windows.

```sh
npm --prefix web ci && npm --prefix web run build
cargo install --locked --path .
```

The release binary carries the dashboard, so `afterturn` runs from anywhere.

## Your agent home on two computers

Afterturn keeps your profile (shared instructions, skills, MCP entries) and your memory vault in one private Git repository, so every computer and every agent works from the same setup.

On the first computer, create an empty private repository (for example on GitHub), then run the commands below. With the [GitHub CLI](https://cli.github.com) signed in, `afterturn home init ~/afterturn-home --github afterturn-home` creates the private repository in your account and does the first sync, so skip the second and third command.

```sh
afterturn home init ~/afterturn-home
cd ~/afterturn-home && git remote add origin <your-private-repo-url>
afterturn sync                 # commit, pull, push
afterturn link                 # put skills and instructions where each agent reads them
afterturn mcp                  # print each agent's MCP registration command (--apply runs them)
afterturn hooks --apply        # hand sessions over automatically, see below
afterturn service install      # run `afterturn serve --sync` when you log in
afterturn doctor               # check that all of it works
```

On the second computer:

```sh
git clone <your-private-repo-url> ~/afterturn-home
afterturn home use ~/afterturn-home
afterturn link && afterturn mcp --apply && afterturn hooks --apply && afterturn service install
afterturn project add billing --repo ~/code/billing   # where each synced project is checked out here
```

What lives where:

| Path in the home | Purpose |
| --- | --- |
| `afterturn.toml` | Agent locations and MCP servers. Adjust a path here if an agent reads from somewhere else. |
| `profile/instructions/AGENTS.md` | Instructions shared by every agent, linked as `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md` and Copilot's instructions file. |
| `profile/skills/<name>/` | Skills authored once and linked into each agent's skills folder. |
| `vault/` | The Afterturn vault. Obsidian [can open it](#open-the-vault-in-obsidian) as a folder. Its search index is rebuilt on each machine and never committed. |

`afterturn link` never overwrites a file it did not create: it reports it as skipped, and `--replace` moves it aside first. `--dry-run` shows the plan. Removing a skill from the home removes its links on the next run. Where Windows does not allow symlinks, files are copied and refreshed by each `link`.

Skills:

```sh
afterturn skill import ~/.claude/skills/code-review   # bring an existing skill into the home
afterturn skill export code-review --out code-review.zip   # upload to claude.ai or ChatGPT
```

A skill is kept once and linked into Claude Code, Codex and Copilot. After the first `afterturn link` on a computer, `skill import` and every sync link new skills there by themselves. An agent that was never linked, and a skill of the same name that you put there yourself, are left alone.

`afterturn serve --sync` pulls on start and commits, pulls and pushes every `sync_interval_secs`. If the same note changed on both computers, the sync stops, keeps your local commit and lists the files to resolve with Git. A registered project checkout path is stored per machine in `vault/.afterturn/local.json`.

The plan behind this is in [Portable agent home](docs/portable-agent-home.md).

## Move chosen context to another computer

Computers that share a home get everything through sync. To take only a part along, there are two ways.

**Once, in a file.** Pack whole projects, single notes or decisions, or skills, move the file in any way you like, and unpack it there:

```sh
afterturn pack --record "Retry payments with idempotency keys" --skill code-review --out context.zip
afterturn unpack context.zip            # shows what would change
afterturn unpack context.zip --apply
```

Use `--project billing` for a whole project. A decision or note brings what it needs: the decision that replaced it, the files that belong to it if they are kept in Afterturn, and the drawings it shows. A new project is created with its name, and its checkout is set there with `afterturn project add <id> --repo <checkout>`. What already exists and differs stays as it is unless you add `--replace`. A Personal note arrives with **Give to agents** off. Packing stops at a likely credential. The file is not encrypted.

**Continuously, over Git.** The cloud memory described below is itself a home. Clone it on the other computer and run `afterturn home use` and `afterturn link` there: it has the chosen projects, your skills and instructions, and what is recorded in those projects comes back. Skills, instructions and Personal notes only go out. There is one selection, shared with your cloud agents.

## Agents in the cloud

A Codex or Claude Code session in the vendor's cloud cannot reach the Afterturn on your computer. It can check out a repository, so Afterturn keeps a second private one for it, the **cloud memory**, with only what you choose. Your home repository holds all of your notes, so do not attach that one.

```sh
afterturn cloud init --github my-cloud-memory   # or --url <empty private repository>
afterturn cloud add billing                     # choose projects
afterturn cloud status                          # see what goes
afterturn sync                                  # also part of `afterturn serve --sync`
afterturn cloud setup                           # print the environment's setup script
```

Then, in the cloud environment of Claude Code or Codex, add the cloud memory repository beside the code and paste the printed text as the setup script. It tells the agent where its memory is. The agent reads and writes the Markdown with Git and needs nothing installed.

| Goes to the cloud | Stays at home |
| --- | --- |
| Records and attachments of the projects you add | Every other project, including its name |
| Personal notes with **Give to agents in every project** turned on | All other Personal notes |
| Your instructions, skills and `afterturn.toml` | Findings you have not kept yet |

At each sync, Afterturn takes back handoffs, notes, decisions and attachments of the chosen projects, also from a branch the agent pushed. Changes in the cloud to Personal, instructions or skills are not taken. A cloud handoff is the agent's own report, so its Git state is not shown as observed. If a record changed in both places, both versions stay, the rest is synced, and `afterturn cloud resolve <path> --keep home` or `cloud` settles it. A file deleted in the cloud stays in your home.

`afterturn cloud remove billing` takes a project out, but the repository's Git history keeps what was sent. Delete the repository to remove it for good. The cloud sees the state of your last sync.

## Automatic handoffs

`afterturn hooks` shows, and with `--apply` adds, two hooks in the settings of Claude Code, Codex and Copilot CLI. They work in a repository registered with `afterturn project add <id> --repo <checkout>`, including its worktrees, and stay silent everywhere else.

- **When a session starts,** the agent receives the project ID, the latest handoff, what Git shows now compared with that handoff, and the decisions that still apply. This reads the vault directly, so it works while the service is stopped.
- **When the agent finishes a turn** and the repository changed without a new handoff, it is asked once to save one with `handoff_save`. While the session keeps changing files it is asked again at most every 30 minutes (`ask_interval_mins` under `[handoff]` in `afterturn.toml`). Saving needs the running service.

Afterturn does not write a handoff itself or read the conversation: the agent describes its work, and Git state is observed separately. Changes are detected per repository, so when two sessions share one checkout, either may be asked. An agent that did not make the changes is told to skip the request.

Existing settings are kept, and a changed file is backed up beside the original first. Codex asks you to review new hooks once with `/hooks`. `afterturn hooks --remove --apply` takes them out. Set `AFTERTURN_HOOKS=off` for scripted runs such as `claude -p`, where an extra turn would change the output.

## Check the setup

`afterturn doctor` checks the home, each project's checkout, the running service and its MCP endpoint, sync and the remote, and for each enabled agent the MCP registration, links and hooks. It names what is broken and the command that repairs it, changes nothing, and exits with 1 when something is broken. Hooks count as working only after the agent has run one: until then doctor says they have never run. It reads the MCP registration from each agent's own settings file, and skips an agent that is not installed.

## Passwords and tokens

Records travel through Git, so Afterturn looks for credentials twice. It recognizes common token formats, private keys, passwords in URLs, and values assigned to names such as `password` or `api_key`.

- **On save,** through MCP or the dashboard, a match is replaced with `[secret removed]`. The response counts them in `masked_secrets`.
- **On sync,** a changed line anywhere in the home that matches stops the sync before anything is committed, and lists the file and line. This covers edits in Obsidian and imported notes. If the match is harmless, run `afterturn sync --allow-secrets` once.

`afterturn doctor` also lists matches in files that were there before. If one is real, replace the credential itself: Git history keeps what was synced. Unusual formats, and a password without a digit, are not recognized, and binary files are not checked, so agents are still told to leave secrets out.

## Run locally

Requires a current stable Rust toolchain, Git, Node 20.19+ or 22.12+ and npm. From the checkout:

```sh
npm --prefix web ci
npm --prefix web run build
cargo build --locked
./target/debug/afterturn init --vault /path/to/new-afterturn-vault
./target/debug/afterturn project add --vault /path/to/new-afterturn-vault demo --name "Demo project"
./target/debug/afterturn serve --vault /path/to/new-afterturn-vault
```

Open **http://127.0.0.1:8765** for the dashboard. The MCP endpoint is **http://127.0.0.1:8765/mcp**. To observe a local Git checkout, add `--repo /path/to/demo-checkout` when registering the project. Omit it if the project has no local checkout. Restart the service after adding a project.

`init` accepts a new or empty directory, or reopens an Afterturn vault. It does not adopt an unrelated vault. Projects are under `projects/<id>/`, including the separate `personal` scope. The registry lives under `.afterturn/` in the vault. Back up the registry and the complete project directories, including their Markdown and attachments. A `.afterturn/basic-memory/` folder left by an older version is no longer used and can be deleted.

The original Basic Memory prototype scripts remain under `setup/` for reference only. Afterturn does not use Basic Memory and does not read or update its `shared` project. It changes agent settings only when you run `afterturn link` or `afterturn mcp --apply`.

## Connect an agent

Add a separate Streamable HTTP MCP entry named `afterturn` in your client. For a Codex CLI session, you can pass the URL without creating a persistent entry:

```sh
codex -c 'mcp_servers.afterturn.url="http://127.0.0.1:8765/mcp"'
```

For GitHub Copilot CLI, use the interactive `/mcp add` flow and select HTTP, or explicitly create a separate entry:

```sh
copilot mcp add --transport http afterturn http://127.0.0.1:8765/mcp
```

**Copilot in VS Code** reads the same user file, `~/.copilot/mcp-config.json`, when **Copilot** is chosen as the session target. Registered there, the server is available in every session and workspace. Without the `copilot` command on this computer, run `afterturn mcp --agent copilot --apply`, which adds the entry to that file and keeps the others. VS Code's older **Local** target uses its own `mcp.json` and applies the tool selection only to the current request, so there the tools can seem to need choosing again and again. VS Code has [deprecated it](https://code.visualstudio.com/docs/agent-customization/migrate-customizations). Copilot also reads its hooks, skills and instructions from `~/.copilot`.

Copilot asks before it calls an MCP tool. In the CLI, choose **Yes, and don't ask again** to save that for the repository. If the server is registered but missing, check `copilot mcp list`: a disabled server stays off in later sessions. On a Business or Enterprise plan, an administrator can also block MCP servers.

Start a new session after registration. Ask the agent to use `project_list`, then specify the project ID explicitly when recording or finding memory.

| MCP tool | Purpose |
| --- | --- |
| `project_list` | Discover project IDs and the separate Personal scope. |
| `note_search`, `note_read` | Find a decision or note in one project or across all, and open it. |
| `note_history` | See what a decision replaced or was replaced by, its earlier versions, and the handoffs and files linked to it. |
| `note_save` | Create a note or decision. To update it, pass its exact path and current revision. |
| `attachment_save`, `attachment_read` | Store and retrieve an original diagram under the owning project's `assets/` folder. |
| `artifact_save`, `artifact_search`, `artifact_read` | Remember a demo, picture or other file of the repository, find its latest version, and open it. |
| `handoff_save`, `handoff_latest` | Record and retrieve a project's current handoff. |
| `tool_register`, `tool_list` | Register external references and discover them alongside local skill notes. |
| `project_instructions` | Discover instruction notes and their declared scopes within one project. |

A useful handoff includes the goal, changes, last verification command and result (if run), and next step. The agent supplies the verification report. Afterturn only runs read-only Git inspection on a registered checkout, and distinguishes the branch/commit observation from the reported test result. Matching refs do not certify uncommitted file contents. Personal also supports classified notes such as personal instructions. Handoffs and external tool registrations require a work project.

## From handoffs to lasting memory

A handoff describes one session and is replaced by the next. What should outlast it goes through one review:

1. An agent can add up to three findings under `learned` when it saves a handoff, such as a cause it traced or a constraint it ran into.
2. They wait in the dashboard under **Sort findings**, one at a time. Until you decide, they are out of search and no agent is shown them.
3. **Keep** turns one into an ordinary note that names the agent, handoff and commit it came from. New sessions in that project list the kept titles, and search finds the text. **Discard** hides it.

A finding is still the agent's claim. The review is yours, and Afterturn does not check it. A finding with the title of an existing record, or of one you already decided on, is not suggested again. The suggestions are Markdown files in the project's `learned/` folder and sync like the rest.

## What a decision is linked to

Afterturn connects records to the work around them, so that a decision comes up when its files are touched and can be traced back later.

| Link | Where it comes from |
| --- | --- |
| Decision or note to files | `files` on the record, named by whoever wrote it. A folder covers what is in it. |
| Decision or note to a commit | `git_commit`, which Afterturn observes in the project's checkout when the record is created. |
| Handoff to records | `records` on the handoff, named by the agent. |
| Handoff to files | `git_changed`, the files Git shows as changed since the handoff before it, up to 100. When that handoff's commit is not on the current branch, only uncommitted files count. |
| Decision to its replacement | `superseded_by` on the older decision. |

**Search follows the work in progress.** In a project search, records about files that are uncommitted or changed on the current branch move up. On the default branch the last five commits count instead. A record that names the file moves furthest, then one that names its folder, then one used in a handoff that changed it. Each such result says why in `near`. This only reorders what the words matched, and superseded decisions stay last. A session's opening list of decisions uses the same order. Search looks at the registered checkout; an agent in another worktree can pass its own `files`. With `files` and no query, `note_search` lists every record about them. A search across projects is not reordered.

**How it got here,** below a record in the dashboard, shows the decisions that replaced each other, the linked files and commit, and the handoffs that used it. A slider above the text opens its earlier versions and marks the words that changed. Agents get the same from `note_history`. Earlier versions come from the Git history of the vault, up to the last 30 commits of that file. Each sync makes one commit, so two saves between syncs appear as one version. A vault outside Git shows none. Likely credentials in old text are masked in this view, but remain in Git.

## Demos, pictures and other files

An HTML demo, a picture, a diagram or a PDF can be part of the memory too. Ask an agent to remember one: `artifact_save` writes a card, and the file stays where it is in the repository. The card holds the path, a description, the decisions it belongs to, the repository's commit and a fingerprint of the content. Agents see the latest cards when a session starts, beside matching notes in `note_search`, and on the decision itself in `note_read`.

- **Which one is the latest?** A new file can replace an older card, which then names the latest version. One file has one current card.
- **Did it change?** Each read compares the file with the fingerprint. `changed` means that the description may be out of date. Passing `file` again records the present content. Line endings do not count.
- **Moving it into Afterturn.** Ask for it, and the agent sets `keep_in` to `afterturn`. A copy goes to `assets/artifacts/` in the vault and syncs with the memory. The card keeps its path, history and decisions, and points to the copy. The repository file is not removed. If it is edited later, the card shows `repo_state: changed`, and Afterturn's copy still counts until someone records the new content. A newer copy never overwrites an older one, and `keep_in: repo` points back to the repository.

A copy can be up to 8 MiB, because it stays in the home's Git history, and a text file that seems to contain a credential is refused. A file outside the project's repository has to be copied into it first. On a computer without the checkout, only files kept in Afterturn can be opened. The dashboard shows the latest files on the project page and on the decision they belong to, with a preview of pictures and HTML pages. A page runs in a sandbox without network access, so fonts and scripts it loads from elsewhere are missing there.

## Memory across projects

A note in **Personal** belongs to no project. No agent receives one on its own unless you open it in the dashboard and turn on **Give to agents in every project**. The text of those notes is then part of every session start in a registered checkout, shortened when it is long, and so reaches that agent's model provider. The choice is stored as `give_to_agents: true` in the note, and MCP has no tool to change it. An agent can still open Personal when you ask it to.

`note_search` with a `project_id` stays in that project. Without one it searches every project and the Personal notes you give to agents, and each result names its project. In the dashboard, the search on **Today** covers everything, including all of Personal, and a project page searches that project.

## Write and organize project memory

The dashboard opens on **Today**: the next step of the last handoff, buttons that copy the command to continue it with Claude, Codex or Copilot, what needs you, and the records saved last. Beside it, one line folds once for every project. A denser fold was saved to more recently, a deeper one holds more records, and red marks commits that no handoff describes or findings to sort. Point at a fold to see its name, and open it from there. The top bar shows when the home last synced, or why it stopped.

Open a project to add a record, or open an existing record to edit it. Write Markdown, preview the rendered result, then save. The editor and MCP check the same revision before updating. If another client has saved a newer revision, keep your draft and compare the latest saved record before retrying.

To organize an imported skill, open the existing `SKILL.md` note, edit it, choose **Local skill**, and select its supporting notes. It appears under **Tools**. To organize an `AGENTS.md` note, choose **Instruction** and enter the repository or directory it applies to. Leave the scope blank for project-wide guidance. Both changes preserve the note path and existing links. Scoped instructions are available for agents to read through MCP. Registering a skill in the vault does not install it in an agent client.

You can still edit Markdown in an external editor such as Obsidian. Keep the frontmatter and project folder in place. Afterturn notices changed files within a second, reindexes them, and the dashboard reloads when you return to its tab.

### Open the vault in Obsidian

Obsidian is optional and needs no plugin. Choose **Open folder as vault** and select `vault/` in your home.

- New records are named after their title, such as `retry-payments-3fa2b1c4.md`, so the file list and graph can be read. A record keeps its file name when its title changes. Records made before this keep their random names.
- A handoff links to the records it used. Other references between records, such as `superseded_by`, are plain paths in the frontmatter, which Obsidian shows as text.
- Put a new note directly in a project's `notes/` or `decisions/` folder. Afterturn does not read notes in the vault's root or in subfolders. In Obsidian, **Settings > Files and links** sets where new notes go.
- Obsidian does not correct paths in the frontmatter when you rename a record. `afterturn doctor` lists those, and the notes Afterturn does not read.
- An edit in Obsidian does not change `updated`, so the record does not move up in the dashboard's recent list.
- Your Obsidian settings stay on each computer: the home's `.gitignore` leaves out `.obsidian/` and `.trash/`, and the cloud memory never receives them. To share the settings between your computers, remove the `.obsidian/` line.

## How memory is stored

Each project is a folder, and the folder a record sits in decides its type: `notes/`, `decisions/`, `handoffs/`, `tools/`, `learned/` and `artifacts/`, with attachments under `assets/`. A record is a Markdown file with flat YAML frontmatter:

```markdown
---
title: Separate framework modules
status: accepted
source: framework/docs/module-boundaries.md @ a8e4f90
related:
- payments
---

Adapters depend on the payment core, never the other way round.
```

Decisions use `status`, `source`, `related` and `superseded_by`. Notes and decisions can list `files`. Classified notes use `role` (`skill` or `instruction`), `scope` and `references`. Handoffs and tool registrations keep their fields the same way. Any other key you add, such as `tags`, is kept when Afterturn updates the file. A record's revision is a hash of the file, so an edit made in any editor makes an older revision stale.

Files are written atomically. Search uses SQLite FTS5 in memory, ranks title matches higher and ignores accents, so `istanbul` finds `İstanbul`. Each result has a short excerpt around the match, the decision status if recorded, and the time of the last save. Superseded decisions come last and name their replacement. The time comes from the `updated` key, which Afterturn writes on each save. Records without that key show no time, and an edit in another editor does not change it. The index sits behind a small `SearchIndex` trait in `src/memory/index.rs`, so semantic search or a remote store can be added without touching the record code.

Notes written while Afterturn ran on Basic Memory are converted once, the first time the service reads the vault: `type` and `permalink` are dropped and Afterturn's nested keys are flattened. The note text is not touched. To see or do this yourself, run `afterturn migrate` (lists the notes) and `afterturn migrate --apply`. Commit the converted files with `afterturn sync` on one computer first, so both computers do not convert the same notes.

## Import from Basic Memory

A Basic Memory project folder, such as the old `shared` project, can be copied into an Afterturn project. The first run only shows the plan:

```sh
afterturn project add billing --name "Billing API"
afterturn import basic-memory ~/basic-memory --project billing
afterturn import basic-memory --from shared --project billing --apply   # by name from ~/.basic-memory/config.json
```

Notes with `type: decision` go to `decisions/`, other notes to `notes/`, and images and other files to `assets/` with their folder layout. Relative links to those files are updated, and `[[wikilinks]]` stay as written for Obsidian. Existing files are never overwritten: a name that is taken gets a `-2` suffix. Each imported note records `imported_from`, so a second run skips what already arrived. Hidden folders such as `.basic-memory` and `.obsidian` are left out, and the source folder is not changed.

## Record a decision with a diagram

In the owning project, save a new diagram using `attachment_save` with `project_id`, a path such as `assets/module-boundaries.png`, and its padded base64 `data`. You can also copy the image into the same location in the project folder. Each original can be up to 8 MiB. PNG, JPEG, GIF, WebP and SVG display directly in a note. The dashboard offers the original draw.io file for download and can display a local preview. Choose a new path for a revised drawing when an earlier decision still cites the original.

For a drawing such as `assets/module-boundaries.drawio`, keep the editable file and link it from the note with `[Module boundaries](../assets/module-boundaries.drawio)`. To supply a preview, place `module-boundaries.svg` or `module-boundaries.png` in the same folder. Previews use local files. Existing drawings can be copied into the vault with their original names.

For MCP clients, raster attachments return image content. SVG and draw.io return the original UTF-8 XML as a typed embedded resource. Use XML exports without a DTD declaration. An agent that needs a raster view can read a corresponding PNG export.

Use `note_save` with `kind: "decision"`. Describe the rationale and open questions in the body. Add a searchable caption, for example `![Adapters depend on the payment core](../assets/module-boundaries.png)`. The optional `decision` object records known facts.

```json
{
  "status": "accepted",
  "source": "framework/docs/module-boundaries.md @ a8e4f90",
  "related_projects": ["payments"]
}
```

Use registered project IDs. An older decision can be linked to its replacement by setting `status` to `superseded` and `superseded_by` to the replacement's project-relative decision path. Omitting the decision object on update preserves it. Supplying the object replaces its fields. Older decisions with no recorded status remain unclassified.

To pick up the work, search the owning project by the caption or rationale, call `note_read`, then pass its `path` as `note_path` and the image link as `path` to `attachment_read`. The dashboard displays the same image and links to related projects and successor decisions.

## Verify the pilot

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python3 tests/smoke.py
python3 tests/home.py   # two simulated computers sharing one home
python3 tests/hooks.py  # session start and end hooks for each agent
python3 tests/history.py # links to files and handoffs, search order, versions
python3 tests/artifacts.py # demos and pictures: versions, moving, a second computer
python3 tests/cloud.py  # what reaches the cloud memory and what comes back
python3 tests/obsidian.py  # edits, renames and settings the way Obsidian makes them
python3 tests/pack.py   # chosen context on another computer, skills in every agent
python3 tests/doctor.py # broken connections, and secrets on save and sync

# Install the Playwright Chromium once, or set AFTERTURN_CHROMIUM to a compatible executable.
cd web
npx playwright install chromium
npm test
```

Python 3 is needed only for these acceptance scripts. The smoke test opens two independent MCP protocol sessions against a real Afterturn service. It covers legacy note conversion, project isolation, editor changes, stale revisions, handoff ordering, Git drift, and restart. Playwright starts a separate synthetic instance. Neither test uses your own vault or model credentials.

For a local visual demo after building, run `python3 tests/demo.py` and open **http://127.0.0.1:8871**. The demo uses temporary notes and a synthetic Git checkout, removed on exit.

For a decision readback, open the demo’s Northstar Framework project and select **Choose module boundaries for payment services**. For real-client acceptance, use a synthetic vault. Have Codex save a decision and handoff with unique test text. In a fresh Copilot CLI session, ask it to find the decision and latest handoff using only Afterturn. Compare the result with Markdown and the dashboard. Insist on a readback from each client, not just a successful exit.

## Scope

This pilot binds to loopback only. Remote access (claude.ai or phone), live agent status, and plugin installation are outside this release. Two-computer use works through Git sync. See [what Afterturn is for](PRODUCT.md), [the roadmap and decisions](AFTERTURN.md) and [the design notes](DESIGN.md).

## License

[MIT](LICENSE). The Mac app contains other open-source software and a font; their notices are in `THIRD-PARTY-NOTICES.txt` on the disk image and inside the app.
