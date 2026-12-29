"""Doctor and secret acceptance: break each connection and see it named.

Uses a real service, a real home and settings files in each agent's own format.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from home import Machine
from hooks import hook
from support import BIN, Mcp, create_repo


def doctor(machine: Machine):
    result = subprocess.run([BIN, "doctor"], env=machine.env, text=True, capture_output=True)
    assert not result.stderr, result.stderr
    return result.returncode, result.stdout


def run(base: Path):
    machine = Machine(base, "laptop")
    code, text = doctor(machine)
    assert code == 1 and "afterturn home init" in text

    # Stand-ins, so the result does not depend on what this computer has installed.
    programs = base / "bin"
    programs.mkdir()
    (programs / "claude").write_text("")
    machine.env["PATH"] = os.pathsep.join([str(programs), "/usr/bin", "/bin"])
    for name in ("CLAUDE_CONFIG_DIR", "COPILOT_HOME"):
        machine.env.pop(name, None)
    machine.run("home", "init", machine.home)
    repo = base / "billing"
    create_repo(repo)
    machine.run("project", "add", "billing", "--repo", repo)

    with machine.serve() as server:
        port = int(server.url.rsplit(":", 1)[1])
        manifest = machine.home / "afterturn.toml"
        manifest.write_text(manifest.read_text().replace("port = 8765", f"port = {port}"))
        code, text = doctor(machine)
        assert code == 1, text
        for expected in (f"MCP answers on port {port}", "last synced", "MCP server afterturn is not registered",
                         "afterturn hooks --agent claude --apply", "not linked", "codex     not installed here"):
            assert expected in text, f"{expected!r} missing from:\n{text}"

        remote = base / "remote.git"
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(remote)], check=True)
        machine.git("remote", "add", "origin", str(remote))
        machine.run("sync")
        machine.run("link", "--agent", "claude")
        machine.run("hooks", "--agent", "claude", "--apply")
        settings = machine.user / ".claude.json"
        settings.write_text(json.dumps({"mcpServers": {"afterturn": {"type": "http", "url": server.url + "/mcp"}}}))
        code, text = doctor(machine)
        assert code == 0 and "never run" in text and "FAIL" not in text, text

        # Run the hook the way Claude Code does.
        claude = json.loads((machine.user / ".claude/settings.json").read_text())
        hook(machine, claude["hooks"]["SessionStart"][0]["hooks"][0]["command"], repo, "s1")
        code, text = doctor(machine)
        assert code == 0 and "Everything works." in text, text

        # A credential in a handoff or note is replaced before it reaches a file.
        secret = "hunter2-" * 2 + "tail"
        mcp = Mcp(server.url, "claude")
        saved = mcp.call("handoff_save", project_id="billing", agent="Claude", goal="Deploy", changes="Set it up.",
                         verification={"command": f"DB_PASSWORD={secret} make test", "result": "4 passed"},
                         next_step="Ship.")
        assert saved["masked_secrets"] == 1
        assert saved["verification"]["command"] == "DB_PASSWORD=[secret removed] make test"
        note = mcp.call("note_save", project_id="billing", kind="note", title="Access", markdown=f"password: {secret}")
        assert note["masked_secrets"] == 1 and secret not in note["markdown"]
        clean = mcp.call("note_save", project_id="billing", kind="note", title="Clean", markdown="Nothing here.")
        assert "masked_secrets" not in clean
        assert not any(secret in file.read_text() for file in (machine.home / "vault").rglob("*.md"))

        # One typed in another editor is reported by place, never by value, and is not committed.
        typed = machine.home / "vault/projects/billing/notes/typed.md"
        typed.write_text(f"---\ntitle: Typed\n---\n\npassword: {secret}\n")
        blocked = subprocess.run([BIN, "sync"], env=machine.env, text=True, capture_output=True)
        assert blocked.returncode != 0 and "notes/typed.md:5" in blocked.stderr and secret not in blocked.stderr
        code, text = doctor(machine)
        assert code == 0 and "notes/typed.md:5" in text and secret not in text, text
        typed.unlink()

        # Copilot in VS Code reads Copilot CLI's file but does not bring its command.
        assert "If you use Copilot in VS Code" in text
        copilot = machine.user / ".copilot"
        assert "For Copilot in VS Code" in machine.run("mcp", "--apply")
        assert not (copilot / "mcp-config.json").exists()
        copilot.mkdir(exist_ok=True)
        (copilot / "mcp-config.json").write_text('{"mcpServers": {"other": {"type": "http", "url": "https://example.test"}}}')
        assert "copilot  registered" in machine.run("mcp", "--agent", "copilot", "--apply")
        assert "already registered" in machine.run("mcp", "--agent", "copilot", "--apply")
        servers = json.loads((copilot / "mcp-config.json").read_text())["mcpServers"]
        assert list(servers) == ["other", "afterturn"]
        assert servers["afterturn"] == {"type": "http", "url": server.url + "/mcp", "tools": ["*"]}
        assert re.search(r"copilot +MCP server afterturn registered", doctor(machine)[1])
        (copilot / "settings.json").write_text('{"disabledMcpServers": ["afterturn"]}')
        code, text = doctor(machine)
        assert code == 1 and "copilot mcp enable afterturn" in text, text
        (copilot / "settings.json").unlink()

        machine.run("project", "add", "later")
        code, text = doctor(machine)
        assert code == 1 and "different project list" in text, text
        settings.write_text(json.dumps({"mcpServers": {"afterturn": {"url": "http://127.0.0.1:1/mcp"}}}))
        assert "points to http://127.0.0.1:1/mcp" in doctor(machine)[1]
        settings.write_text(f'{{"token": "{secret}" oops')
        text = doctor(machine)[1]
        assert "cannot be parsed" in text and secret not in text, text

    code, text = doctor(machine)
    assert code == 1 and re.search(r"FAIL +service +no Afterturn on port", text), text


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: Copilot registered without its command; doctor on a missing home, each broken connection and a healthy one; secrets masked on save and held back from sync.")
