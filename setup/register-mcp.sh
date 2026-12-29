#!/usr/bin/env bash
# Registers the basic-memory MCP server (stdio, project "shared") for Codex, Claude Code,
# Claude Desktop and Copilot. Existing MCP entries are preserved; every file is backed up
# as <file>.bak-<timestamp> before it is changed. Safe to re-run (no-op when up to date).
set -euo pipefail

export PATH="$HOME/.local/bin:/opt/homebrew/bin:$PATH"
SERVER_NAME="basic-memory"
PROJECT_NAME="shared"
BM_BIN="$(command -v basic-memory || true)"
[ -n "$BM_BIN" ] || { echo "basic-memory not found; run setup/install.sh first" >&2; exit 1; }
STAMP="$(date +%Y%m%d-%H%M%S)"

CODEX_CONFIG="$HOME/.codex/config.toml"
CLAUDE_CODE_CONFIG="$HOME/.claude.json"
CLAUDE_DESKTOP_CONFIG="$HOME/Library/Application Support/Claude/claude_desktop_config.json"
COPILOT_MCP_CONFIG="$HOME/.copilot/mcp-config.json"

log() { printf '[register-mcp] %s\n' "$*"; }
backup() {
  if [ -f "$1" ]; then
    cp -p "$1" "$1.bak-$STAMP"
    log "backup: $1.bak-$STAMP"
  fi
}

# JSON clients: set mcpServers[SERVER_NAME], keep every other key untouched.
register_json() {
  local file="$1" flavor="$2" mode
  for mode in check write; do
    local out
    out="$(python3 - "$mode" "$file" "$flavor" "$SERVER_NAME" "$BM_BIN" "$PROJECT_NAME" <<'PY'
import json, os, sys, tempfile
mode, path, flavor, name, binary, project = sys.argv[1:]
entry = {"command": binary, "args": ["mcp", "--project", project]}
if flavor == "copilot":
    entry = {"type": "local", **entry, "env": {}, "tools": ["*"]}
data = {}
if os.path.exists(path):
    with open(path) as f:
        text = f.read().strip()
    data = json.loads(text) if text else {}
servers = data.setdefault("mcpServers", {})
if mode == "check":
    print("unchanged" if servers.get(name) == entry else "changed")
    sys.exit(0)
servers[name] = entry
fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path))
with os.fdopen(fd, "w") as f:
    json.dump(data, f, indent=2, ensure_ascii=False)
    f.write("\n")
os.chmod(tmp, (os.stat(path).st_mode & 0o777) if os.path.exists(path) else 0o600)
os.replace(tmp, path)
print("written")
PY
)"
    if [ "$mode" = check ]; then
      if [ "$out" = unchanged ]; then
        log "$flavor: already registered ($file)"
        return
      fi
      mkdir -p "$(dirname "$file")"
      backup "$file"
    fi
  done
  log "$flavor: registered $SERVER_NAME in $file"
}

register_codex() {
  mkdir -p "$(dirname "$CODEX_CONFIG")"
  touch "$CODEX_CONFIG"
  if grep -Eq "^\[mcp_servers\.\"?${SERVER_NAME}\"?\]" "$CODEX_CONFIG"; then
    log "codex: already registered ($CODEX_CONFIG)"
    return
  fi
  backup "$CODEX_CONFIG"
  {
    printf '\n[mcp_servers.%s]\n' "$SERVER_NAME"
    printf 'command = "%s"\n' "$BM_BIN"
    printf 'args = ["mcp", "--project", "%s"]\n' "$PROJECT_NAME"
    printf 'startup_timeout_sec = 30\n'
  } >> "$CODEX_CONFIG"
  python3 -c 'import sys, tomllib; tomllib.load(open(sys.argv[1], "rb"))' "$CODEX_CONFIG"
  log "codex: registered $SERVER_NAME in $CODEX_CONFIG"
}

register_claude_code() {
  if ! command -v claude >/dev/null 2>&1; then
    log "claude-code: 'claude' CLI not found, skipped"
    return
  fi
  if claude mcp get "$SERVER_NAME" >/dev/null 2>&1; then
    log "claude-code: already registered (user scope)"
    return
  fi
  backup "$CLAUDE_CODE_CONFIG"
  claude mcp add --scope user "$SERVER_NAME" -- "$BM_BIN" mcp --project "$PROJECT_NAME" >/dev/null
  log "claude-code: registered $SERVER_NAME (user scope, $CLAUDE_CODE_CONFIG)"
}

register_codex
register_claude_code
register_json "$CLAUDE_DESKTOP_CONFIG" "claude-desktop"
register_json "$COPILOT_MCP_CONFIG" "copilot"
log "done. Restart ChatGPT/Codex, Claude Desktop and Copilot to load the server."
