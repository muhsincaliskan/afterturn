#!/usr/bin/env bash
# Installs uv + basic-memory and registers the "shared" memory project. Safe to re-run.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MEMORY_DIR="$ROOT/memory"
PROJECT_NAME="shared"
export PATH="$HOME/.local/bin:/opt/homebrew/bin:$PATH"

log() { printf '[install] %s\n' "$*"; }

if ! command -v uv >/dev/null 2>&1; then
  if command -v brew >/dev/null 2>&1; then
    log "installing uv via Homebrew"
    brew install uv
  else
    log "installing uv via official installer"
    curl -LsSf https://astral.sh/uv/install.sh | sh
  fi
else
  log "uv present: $(uv --version)"
fi

if ! command -v basic-memory >/dev/null 2>&1; then
  log "installing basic-memory (uv tool, uv-managed Python)"
  uv tool install basic-memory
else
  log "basic-memory present: $(basic-memory --version 2>/dev/null | tail -1)"
fi

# Local-only: no self-updates, no cloud promotion.
basic-memory config set auto_update False >/dev/null
basic-memory config set cloud_promo_opt_out True >/dev/null
log "config: auto_update=False, cloud_promo_opt_out=True"

mkdir -p "$MEMORY_DIR"/{preferences,decisions,repos,topics}

project_registered() {
  python3 - "$PROJECT_NAME" <<'PY'
import json, os, sys
path = os.path.expanduser("~/.basic-memory/config.json")
projects = json.load(open(path)).get("projects", {}) if os.path.exists(path) else {}
sys.exit(0 if sys.argv[1] in projects else 1)
PY
}

if project_registered; then
  log "project '$PROJECT_NAME' already registered"
else
  log "registering project '$PROJECT_NAME' -> $MEMORY_DIR"
  basic-memory project add "$PROJECT_NAME" "$MEMORY_DIR" --local
fi
basic-memory project default "$PROJECT_NAME" >/dev/null
log "default project: $PROJECT_NAME"

log "done. MCP command: $(command -v basic-memory) mcp --project $PROJECT_NAME"
