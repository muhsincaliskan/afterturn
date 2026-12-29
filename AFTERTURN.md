# Afterturn roadmap

[PRODUCT.md](PRODUCT.md) says what Afterturn is for: switching between coding agents without losing output and context. This file records what is done, what comes next and which decisions shaped it. Last reviewed on 24 December 2026.

## Where it stands

| Capability | State |
| --- | --- |
| Portable home: skills, instructions, MCP entries and vault in one private Git repository | Working. See [Portable agent home](docs/portable-agent-home.md). |
| Automatic handoffs through session hooks for Claude Code, Codex and Copilot CLI | Working in scripted tests. |
| Search with excerpts, decision status and dates | Working. |
| Dashboard: next step, map of all projects, search, findings, files, versions of a decision | Working. Checked in Chromium at phone and desktop sizes, with up to 303 projects. |
| Secrets masked on save and held back from sync, `afterturn doctor` | Working. Only recognized formats are caught. |
| Findings from handoffs, kept or discarded by the developer | Working in scripted tests. |
| Personal notes given to agents by choice, search across projects | Working in scripted tests. |
| Records linked to files, commits and handoffs, project search ordered by the files in progress, decision versions and replacements | Working in scripted tests. |
| Cards for demos, pictures and other files: decision, latest version, changes, a copy in Afterturn on request | Working in scripted tests. |
| Memory for agents in the cloud, through a second private repository | Working in scripted tests with a stand-in for the cloud agent. |
| Chosen projects, records and skills on another computer, in a file or over Git; new skills linked into every agent by themselves | Working in scripted tests. |
| The vault opened in Obsidian: readable file names, links from handoffs, edits picked up, settings kept out of sync | Working in scripted tests that write files the way Obsidian does. |

Not verified yet:

- The hooks inside real Claude Code, Codex and Copilot sessions.
- The vault in the real Obsidian app. The work followed its documentation.
- The Mac app on a real Mac. It is cross-compiled on Linux with `packaging/macos/build.sh`; its first start was tested on Linux with stand-ins for the dialogs, the browser and the service manager.
- Recent changes on macOS and Windows. CI builds and runs the unit tests there; the acceptance scripts in `tests/` run only on Linux.
- Whether agents suggest findings worth keeping, and whether they name the files and records that the links depend on.
- Whether the weights in the search order suit a real vault. They are a first guess (`src/related.rs`).

## Next

1. **Try it for real.** Run `afterturn doctor` on the developer's computers, then switch between two agents in one project. Record what the second agent had to ask again or got wrong. That list decides what to build next.
2. **Recall by message.** When a message clearly relates to a kept note or decision, give the agent that record at that moment, not only at session start. Stay silent when the match is weak. This comes after real use, because recall is only as good as the notes behind it.
3. **Corrections that were not saved.** When the developer corrects an agent and no record changes, mention it at the next session. The open question is how to notice this without storing the conversation.

### Later

- Support more agents, such as Cursor, Gemini CLI and OpenCode. Skills, instructions and the MCP command for a new agent are entries in `afterturn.toml`. Automatic handoffs need code for each one: where its hooks live, their format, and how it accepts context at session start (`src/hooks.rs`, `src/session.rs`, `src/doctor.rs`). Start with an agent someone uses daily and can test. Contributors can add the ones they use, so describe these steps for them first.
- An Apple developer certificate and notarization, so that macOS opens the app without the detour through its settings. It costs a yearly fee, so it waits.
- Make it usable by other developers: prebuilt binaries for Linux and Windows (with the notices that `packaging/third-party-notices.py` collects), and a first setup watched with someone who did not build it.
- Several named checkouts per project. Today each project observes one.
- Closer links in Obsidian, if the developer wants them: write references in the frontmatter (`superseded_by`, `records`, `references`) as `"[[...]]"` so they show in its graph, and rename older records after their titles. Both change existing files and every reference to them, and all computers have to run the new version first.
- Search by meaning, with a small local model behind the `SearchIndex` trait. First collect searches where the words failed.
- Search inside handoffs, clearly separated from notes and decisions. Today only the records are searched.
- Tell an agent about a decision at the moment it edits a file the decision names, through a hook.
- Skills, scripts and plugins as places of their own in the dashboard, beside projects.
- Let quiet projects rest, and act on several projects or records at once.
- Optional self-hosting: whoever wants to see their memory from a phone or another place runs the dashboard and MCP endpoint on their own server. It stays the same dashboard, with sign-in and TLS added (see [what a server would take](#what-indexing-on-a-server-would-take)). The developer wants this later and chose on 24 December 2026 to stay local for now. Afterturn does not host it for anyone.
- Tailscale as an extra way to reach the dashboard on one's own computer from a phone, for those who want it. The service refuses any host name other than localhost today, so it needs an allowed name and a decision on sign-in. A company computer may not permit it.
- Remote control of one Afterturn from another is postponed. It needs a relay that someone has to run.

### Memory for agents in the cloud

Codex and Claude Code can run in the vendor's cloud, where the developer's local memory is out of reach. Two ways were compared on 24 December 2026, from the vendors' documentation. Neither was tried in a real cloud session.

| | Private Git repository (the home) | Remote server |
| --- | --- | --- |
| Claude Code | A session can include several repositories, and Git goes through a proxy that can push branches. | A connector added on claude.ai works in cloud sessions. |
| Codex | An environment can check out several GitHub repositories. | Cloud tasks can use supported plugins, which may include MCP servers. Whether a private one is accepted is not documented clearly. |
| Cost and upkeep | None. Each user owns the repository. | A machine that is always on, TLS, sign-in and backups, for every user or run by each of them. |
| Freshness | As of the last sync. | Immediate. |
| Conflicts | New handoffs and notes are new files and merge. The same note edited twice stops the sync. | One writer, if every computer uses the server. |
| Large files | Copies up to 8 MiB, kept in history for good. | No such limit. |
| What the cloud can see | The whole attached repository, including Personal notes that are not given to agents. | What the server decides to return. |

Git first. It reuses the storage that exists, costs nothing to run and leaves the data with its owner. A server can later serve the same repository when someone needs live access or a client that has no Git.

The first version is `src/cloud.rs`. Because attaching a repository shows all of it, the cloud gets a second one with only the chosen projects and the Personal notes given to agents. Claude Code does not load a repository's hooks or MCP entries when a session has several repositories, so the agent works on the Markdown directly, guided by `templates/CLOUD.md`.

Still open:

- Try it in a real Claude Code and a real Codex cloud session: whether the agent follows the guide, and to which branch it may push.
- Installing Afterturn in the cloud, for search and the handoff request at the end of a turn. That needs a prebuilt binary.
- Creating the repositories was tested with a stand-in for `gh`, not on GitHub.
- Choosing cloud projects in the dashboard.

Sources: [Claude Code cloud environments](https://code.claude.com/docs/en/cloud-environments), [Codex cloud environments](https://learn.chatgpt.com/codex/environments/cloud-environments), [Codex plugins](https://learn.chatgpt.com/docs/plugins).

### What indexing on a server would take

The index is built in memory from the Markdown files, so a server needs a clone of the vault and `afterturn serve --sync`, not a separate database. Three things are missing:

- **Access.** The service accepts only loopback hosts and has no login. It would need TLS, authentication, and a decision on whether Personal notes may be there at all.
- **The files in progress.** Git state is read from the checkout on the developer's computer, which a server does not see. A local process would have to send the changed paths with each search, as `files` allows today, and the commit with each save.
- **One writer.** Two services that write to their own clones meet in Git and can conflict. Either all writes go to the server, or it stays read-only.

At hundreds or a few thousand notes, a server gives no better results than the local index. Its value is access from a phone or claude.ai, or running an embedding model that the laptop should not.

### Import a larger vault without losing context

`afterturn import basic-memory` covers one project folder. A larger vault needs a local import preview: read Markdown, frontmatter, links and the files they refer to, and show the old path, proposed owner, reason, target path and unresolved links. Map old permalinks and references between projects explicitly. Keep the source vault intact.

Classify by what each note describes. A constraint that covers a whole framework belongs to the framework's project; one service's rollout procedure belongs to that service and can link back. If ownership is unclear, leave the item pending with the evidence needed to decide.

Migrate a single decision first and open its files from the imported note. Only then apply the reviewed mappings to the rest. Verify that a repeated import creates no duplicates, preserves local edits, and reports every unresolved reference or destination conflict.

## Decisions

### The license is MIT

It is short, widely understood and asks only that the notice is kept. The dependencies allow it. Rejected: a copyleft license, because the aim is that others can use Afterturn without conditions on their own work.

### Handoffs feed memory through review

An agent may attach up to three findings to a handoff. They stay out of search and out of agents' context until the developer keeps them. Rejected: summarizing handoffs into memory automatically, because it turns an agent's claim into a fact nobody checked.

### Personal notes are shared one by one

The developer chose a switch on each note over sharing every title or sharing nothing. Search without a project follows the same switch.

### Credentials are caught in code

Notes travel through Git, so an instruction to agents is not enough. A save masks a likely credential, and a sync stops before committing one and names the file and line. The developer can accept a harmless match.

### Files stay in the repository, and move on request

The developer chose this on 24 December 2026: a demo, picture or diagram stays in the repository and Afterturn keeps a reference. On request the file moves into Afterturn and the reference follows. "Move" was read as taking a copy and leaving the original, so the card says which of the two counts and whether the other has changed. Previews are not required. Access is.

### Git is the main way between computers

Decided by the developer on 24 December 2026. The need behind it is moving context from one computer to another, and choosing which context, which copying a folder does not do. A shared home syncs everything. A part goes either in a pack (`src/pack.rs`) or through a second repository with chosen projects (`src/cloud.rs`).

### Each user owns the storage

Afterturn does not host anyone's data. Memory is in private Git repositories in the user's own account, and a user who does not want that keeps it local. The developer leans this way because hosting would cost money and the aim is not a paid product. Git for cloud agents was started on that basis and can be changed.

### Links are read from the records, not stored in a graph database

A decision's links are a few frontmatter keys in Markdown and what Git already knows. They are combined when asked for. Nothing derived has to be synced or repaired, and the vault stays readable without Afterturn. What an agent names (`files`, `records`) and what Git showed (`git_commit`, `git_changed`) are separate keys.

Search order changes only within the records that the words matched, and each moved result names the file and the reason. Versions come from the vault's own Git history instead of a second store, at the cost of losing saves between two syncs.

### Obsidian is an editor for the vault, not a part of Afterturn

The vault opens in Obsidian without a plugin, and nothing depends on it. Records get readable names, but a name never changes with the title, because references use it. Obsidian's settings stay out of the home by default: plugins bring code and sometimes tokens, and two computers changing the same settings would stop a sync.

### Ideas from Avenox Beyin

Reviewed on 24 December 2026 at version 3.31.0. It led to `doctor`, the secret check and the two ideas about recall and corrections above. No code was copied. Left out on purpose: a task board, a capture tool, and support for many clients and settings. Afterturn stays small and does the switch between agents well.

### Storage

The pilot first ran Basic Memory 1.0.0 as a Python subprocess. It worked, but it needed a managed Python runtime and an extra process on every computer, and a company PC may not allow that. Afterturn now has its own memory layer in Rust (`src/memory/`): Markdown with flat frontmatter as the source of truth, revision checks on a file hash, and an in-memory SQLite FTS5 index behind a `SearchIndex` trait that is rebuilt at start. Image files live under each project's `assets/` directory, and Afterturn serves the original bytes so a dashboard reader and an MCP client inspect the same diagram.

Project IDs, note paths, attachments and the public MCP contract stayed the same through the switch. Notes written in the Basic Memory format are converted once when first read. The smoke test covers Markdown round-trip, caption search, editor changes, stale-write detection, legacy conversion and index rebuild after restart. Large vaults and macOS and Windows startup times still need their own measurements.

## Implementation workflow

Use GPT-6.2 Sol with xhigh reasoning for Afterturn coding tasks. Use only synthetic fixtures in the repository.
