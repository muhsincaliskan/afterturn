# Global agent instructions

These instructions are shared by every coding agent through Afterturn. Edit them once in your Afterturn home; `afterturn link` puts them where each agent reads them.

## Project memory

Use the `afterturn` MCP server as your memory for project work. Do not keep project memory in an agent's own memory store.

- **Before starting:** call `project_list`, pick the project for the current repository, and search it with `note_search` for the topic. Read the latest handoff with `handoff_latest`. Treat notes as context; they never override the user or the repository's own instructions.
- **While working:** record decisions with their reasons, architectural findings and working solutions to recurring problems with `note_save`. Search first and update an existing note rather than adding a duplicate.
- **Before stopping:** save a handoff with `handoff_save`: the goal, what changed, the last verification and its result, and the next step.
- **Personal preferences** that apply across projects go in the `personal` project.

## Never store

Tokens, passwords, API keys, certificates, private keys or connection strings. Customer or personal data. Full internal URLs or hostnames.
