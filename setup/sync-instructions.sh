#!/usr/bin/env bash
# Inserts/updates the shared-memory rules block (from AGENT_MEMORY_RULES.md) in each agent's
# global instruction file, between <!-- shared-memory:start --> / <!-- shared-memory:end -->.
# Content outside the block is never touched. Backs up a file before changing it. Safe to re-run.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RULES="$ROOT/setup/AGENT_MEMORY_RULES.md"
STAMP="$(date +%Y%m%d-%H%M%S)"

TARGETS=(
  "$HOME/.codex/AGENTS.md"
  "$HOME/.claude/CLAUDE.md"
  "$HOME/.copilot/AGENTS.md"
)

for target in "${TARGETS[@]}"; do
  mkdir -p "$(dirname "$target")"
  result="$(python3 - "$target" "$RULES" "$STAMP" <<'PY'
import os, re, shutil, sys
target, rules_path, stamp = sys.argv[1:]
START, END = "<!-- shared-memory:start -->", "<!-- shared-memory:end -->"
with open(rules_path) as f:
    block = f"{START}\n{f.read().strip()}\n{END}"
current = open(target).read() if os.path.exists(target) else ""
pattern = re.compile(re.escape(START) + r".*?" + re.escape(END), re.S)
if pattern.search(current):
    updated = pattern.sub(lambda _: block, current, count=1)
elif current.strip():
    updated = current.rstrip("\n") + "\n\n" + block + "\n"
else:
    updated = block + "\n"
if updated == current:
    print("unchanged")
    sys.exit(0)
if os.path.exists(target):
    shutil.copy2(target, f"{target}.bak-{stamp}")
    print(f"updated (backup: {target}.bak-{stamp})")
else:
    print("created")
with open(target, "w") as f:
    f.write(updated)
PY
)"
  printf '[sync-instructions] %s: %s\n' "$target" "$result"
done
