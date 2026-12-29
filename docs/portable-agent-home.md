# Portable agent home

Afterturn's next direction: one private Git repository holds everything a developer's coding agents need, and Afterturn installs, syncs and serves it. A new computer, or a second one, needs one clone and one command instead of a manual setup of skills, instructions, MCP entries and memory.

## Problem

The same skills and instruction files are installed by hand into Claude Code, Codex, Copilot, claude.ai and ChatGPT so that they behave alike. Each computer has its own copy, and the copies drift. Project memory lives on one machine, so a session on the other computer starts without it. The macOS app only starts a local port, so it adds packaging work without solving either problem.

## Shape

```
afterturn-home/                  one private Git repository
  afterturn.toml                 home manifest: agent targets, MCP servers
  profile/
    instructions/AGENTS.md       global instructions shared by every agent
    skills/<name>/SKILL.md       skills authored once, with supporting files
  vault/                         the Afterturn vault (projects, notes, attachments)
    .afterturn/projects.json     project registry (synced)
    .afterturn/local.json        machine-local settings, e.g. checkout paths (ignored)
```

The Markdown is the source of truth on every machine. The search index lives in memory, is rebuilt from the Markdown when the service starts, and is never written to the home. The vault is a plain folder of Markdown and attachments, so Obsidian can open it for reading and editing alongside Afterturn.

## Steps

### 1. Consolidate and drop the macOS app

Bring the stacked branches (`macos-package` → `feature/decision-evidence` → `feature/markdown-workspace`) into one line of work. Remove the DMG packaging and the launcher. Afterturn ships as one cross-platform CLI: `afterturn serve` runs the dashboard and MCP endpoint, and `afterturn service install` registers it as a background service (launchd on macOS, a systemd user unit on Linux; a scheduled task command is printed on Windows). On 28 December 2026 the developer asked for a disk image again, so there is a small Mac app: the same binary in a bundle that sets up a home, installs that service and opens the dashboard (`src/app.rs`, `packaging/macos/`). 

**Done when:** the CLI builds on macOS, Linux and Windows; `cargo test`, the smoke test and the Playwright tests pass; no DMG workflow remains.

### 2. Profile sync

`afterturn home init` creates the layout above, a starter instruction file and a starter skill that tells agents to use Afterturn for memory. `afterturn link` links each skill and the instruction file into every configured agent's location. Targets live in `afterturn.toml`, so a wrong or new location is fixed in data, not code. An existing file that Afterturn did not create is moved aside, never overwritten. On Windows without symlink permission, files are copied and refreshed on the next `link`.

Default targets (verify on each machine; adjust in `afterturn.toml`):

| Agent | Skills | Instructions |
| --- | --- | --- |
| Claude Code | `~/.claude/skills/` | `~/.claude/CLAUDE.md` |
| Codex | `$CODEX_HOME/skills/` (`~/.codex/skills/`) | `$CODEX_HOME/AGENTS.md` |
| Copilot CLI | `~/.copilot/skills/` | `~/.copilot/copilot-instructions.md` |

MCP entries are printed as each client's own registration command first (`afterturn mcp`), because client config formats change. Writing them directly can follow once the commands are verified on both machines.

**Done when:** on a fresh machine, `git clone` + `afterturn home use` + `afterturn link` gives every agent the same skills and instructions, and re-running `link` changes nothing.

### 3. Memory sync

`afterturn sync` commits local vault and profile changes, pulls with rebase and pushes. `afterturn serve --sync` pulls on start and commits and pushes changes on an interval while it runs. The memory layer notices files that a pull changed and reindexes them. Machine-specific values (a registered checkout path) move out of the synced registry into `.afterturn/local.json`. A rebase conflict stops the sync and reports the files; it never resolves a note automatically.

**Done when:** a note saved on computer A appears in a search on computer B after a sync, the index is never committed, and a conflicting edit on both machines is reported, not lost.

### 3a. Native memory layer (done)

Afterturn no longer runs Basic Memory. Its own layer in `src/memory/` has three parts with clear boundaries:

- **Storage** (`doc.rs`, `mod.rs`): Markdown files with flat YAML frontmatter, atomic writes, revisions as a file hash, the folder deciding the record type. Unknown frontmatter keys are kept.
- **Index** (`index.rs`): a `SearchIndex` trait with an in-memory SQLite FTS5 implementation. Rebuilt at start, refreshed when files change on disk.
- **Migration** (`legacy.rs`, `import.rs`): notes in the Basic Memory era format are converted once when first read, or with `afterturn migrate`. `afterturn import basic-memory` copies a separate Basic Memory project folder into an Afterturn project after showing the plan.

This removes Python and `uv` from both computers, which matters on a company PC. The MCP tools and the JSON API did not change.

**Next:** semantic search as a second `SearchIndex` (local embeddings, combined with text search), then a remote store behind the same trait for the VPS mode below.

### 4. Connect the agents

The starter instruction file and the `afterturn-memory` skill tell each agent to look up and record project memory through the `afterturn` MCP server. This is what turns a shared folder into shared memory: an agent that is not told to use Afterturn writes to its own memory instead.

**Done when:** Codex saves a decision on one machine and a fresh Copilot or Claude Code session on the other finds it through Afterturn alone.

### 4a. Automatic handoffs (done)

Instructions alone depend on the agent remembering them. `afterturn hooks` adds a session-start hook that provides the latest handoff, current decisions and Git changes since, and a stop hook that asks for a handoff when the repository changed without one (`src/session.rs`, `src/hooks.rs`). The agent writes the handoff; Afterturn does not generate one from the transcript.

**Still to verify:** the same flow in real Claude Code, Codex and Copilot sessions on macOS and Windows. The acceptance test runs the installed commands with each documented input format, not the clients.

### 5. Skill library in the dashboard

The dashboard becomes the place to manage the profile, not only project memory:

- Browse, edit and preview skills and instruction files; see which agents each skill is linked to.
- Add a skill by dragging a folder, a `SKILL.md` or a `.zip` onto the page.
- Export a skill once to several agents: a `.zip` for claude.ai and ChatGPT uploads, and the folder formats for Claude Code, Codex and Copilot.
- Keep the library usable as a Claude Code plugin marketplace (the home repo plus a marketplace definition), so a new machine adds it with one `/plugin marketplace add` command.

### 6. Catalog to choose from

A browsable catalog inside the dashboard shows skills, plugins and MCP servers from public sources, for example Anthropic's public skills repository, Claude Code plugin marketplaces and the MCP registry. Nothing is added automatically. Choosing an item copies it into the library with its source and version recorded, so an update is a deliberate choice and a third-party instruction is read before an agent follows it.

### Later: remote access

When claude.ai or a phone needs the same memory, run the MCP server on a private, authenticated VPS against the same home repository. The local-first setup above stays the default; offline behavior is documented before a remote mode is offered.

Until then nothing needs a login: Git uses the developer's own GitHub access and the local service listens on 127.0.0.1 only. When the server is exposed, put it behind an identity proxy such as Cloudflare Access rather than building accounts into Afterturn.

## Non-goals for now

- Automatic merge of conflicting notes.
- Installing third-party skills without the developer's choice.
- Storing secrets, tokens or credentials in the home repository.
