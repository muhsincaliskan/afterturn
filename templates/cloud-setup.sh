#!/bin/bash
# Tells coding agents in this environment where their Afterturn memory is.
for file in "$HOME/.claude/CLAUDE.md" "${CODEX_HOME:-$HOME/.codex}/AGENTS.md"; do
  mkdir -p "$(dirname "$file")"
  grep -qs "^## Afterturn memory" "$file" && continue
  cat >> "$file" <<'TEXT'

## Afterturn memory

The repository `{repository}` holds this developer's memory: decisions, notes and handoffs from earlier sessions. It is checked out beside the code. Before you start, open its `AGENTS.md` and follow it. Before you stop, save a handoff there, commit and push it as that file describes. If the repository is not in this session, say so in one line and carry on.
TEXT
done
