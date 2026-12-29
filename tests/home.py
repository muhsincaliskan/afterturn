"""Two-machine acceptance for the portable agent home.

Simulates two computers with separate user folders and Afterturn settings that
share one bare Git remote. Uses real Afterturn services and MCP sessions.
"""
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import zipfile

from support import BIN, Mcp, eventually


class Machine:
    def __init__(self, base: Path, name: str):
        self.user = base / name
        self.user.mkdir()
        self.home = self.user / "afterturn-home"
        self.env = {
            **os.environ,
            "HOME": str(self.user),
            "AFTERTURN_CONFIG_DIR": str(self.user / ".config-afterturn"),
            "GIT_AUTHOR_NAME": "Afterturn Test", "GIT_AUTHOR_EMAIL": "test@example.test",
            "GIT_COMMITTER_NAME": "Afterturn Test", "GIT_COMMITTER_EMAIL": "test@example.test",
            "GIT_CONFIG_NOSYSTEM": "1",
            "HOSTNAME": name,
        }
        self.env.pop("CODEX_HOME", None)

    def run(self, *args) -> str:
        result = subprocess.run([BIN, *map(str, args)], env=self.env, text=True, capture_output=True)
        assert result.returncode == 0, f"afterturn {args} failed:\n{result.stdout}\n{result.stderr}"
        return result.stdout

    def git(self, *args) -> str:
        return subprocess.run(["git", "-C", str(self.home), *args], env=self.env, text=True,
                              capture_output=True, check=True).stdout

    def serve(self):
        return Server(self)


class Server:
    def __init__(self, machine: Machine):
        self.machine = machine

    def __enter__(self):
        self.log = (self.machine.user / "serve.log").open("w")
        self.process = subprocess.Popen([BIN, "serve", "--port", "0", "--sync"], env=self.machine.env,
                                        stdout=subprocess.PIPE, stderr=self.log, text=True)
        lines = []
        reader = threading.Thread(target=lambda: lines.append(self.process.stdout.readline()), daemon=True)
        reader.start()
        reader.join(125)
        if not lines or not lines[0].startswith("Afterturn at "):
            self.__exit__()
            raise RuntimeError("Afterturn failed to start:\n" + (self.machine.user / "serve.log").read_text()[-4000:])
        self.url = lines[0].split()[2]
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.send_signal(2)
            self.process.wait(timeout=15)
        self.process.stdout.close()
        self.log.close()


def run(base: Path):
    remote = base / "home.git"
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(remote)], check=True)
    a, b = Machine(base, "laptop"), Machine(base, "workstation")

    # Machine A creates the home, publishes it and links its agents.
    a.run("home", "init", a.home)
    assert a.run("home", "show").strip() == str(a.home.resolve())
    a.git("remote", "add", "origin", str(remote))
    assert "Pushed" in a.run("sync")
    a.run("project", "add", "billing", "--name", "Billing API")
    linked = a.run("link")
    assert "linked" in linked, linked
    claude = a.user / ".claude"
    assert (claude / "skills/afterturn-memory").is_symlink()
    assert "afterturn" in (claude / "skills/afterturn-memory/SKILL.md").read_text()
    assert (claude / "CLAUDE.md").resolve() == (a.home / "profile/instructions/AGENTS.md").resolve()
    assert (a.user / ".codex/skills/afterturn-memory/SKILL.md").is_file()
    assert "up to date" in a.run("link") and "linked" not in a.run("link")
    assert "claude mcp add --transport http --scope user afterturn http://127.0.0.1:8765/mcp" in a.run("mcp")

    # An existing personal instruction file is kept unless the user asks to replace it.
    (a.user / ".copilot/copilot-instructions.md").unlink()
    (a.user / ".copilot/copilot-instructions.md").write_text("mine\n")
    assert "skipped" in a.run("link", "--agent", "copilot")
    assert (a.user / ".copilot/copilot-instructions.md").read_text() == "mine\n"

    # A note saved on A travels to B through the remote.
    with a.serve() as server:
        writer = Mcp(server.url, "laptop-codex")
        writer.call("note_save", project_id="billing", kind="decision",
                    title="Retry with idempotency keys", markdown="Chosen on the laptop. TravelMarker.")
        a.run("sync", "-m", "Record retry decision")
    tracked = a.git("ls-files")
    assert "vault/projects/billing/" in tracked and "TravelMarker" not in tracked
    assert "basic-memory" not in tracked and "local.json" not in tracked and ".db" not in tracked

    subprocess.run(["git", "clone", "-q", str(remote), str(b.home)], env=b.env, check=True)
    b.run("home", "use", b.home)
    assert "billing\tBilling API" in b.run("project", "list")
    b.run("link")
    assert (b.user / ".claude/skills/afterturn-memory").is_symlink()

    with b.serve() as server:
        reader = Mcp(server.url, "workstation-copilot")
        found = eventually(lambda: reader.call("note_search", project_id="billing", query="TravelMarker")["notes"])
        assert found[0]["title"] == "Retry with idempotency keys"
        reader.call("handoff_save", project_id="billing", agent="Copilot", goal="Retry-safe billing",
                    changes="Read the laptop's decision.", next_step="Add the key store.")
        b.run("sync")

    a.run("sync")
    with a.serve() as server:
        handoff = eventually(lambda: Mcp(server.url, "laptop-claude").call("handoff_latest", project_id="billing")["handoff"])
        assert handoff["agent"] == "Copilot"

    # A skill authored once exports as an upload for claude.ai or ChatGPT.
    out = base / "afterturn-memory.zip"
    a.run("skill", "export", "afterturn-memory", "--out", out)
    assert zipfile.ZipFile(out).namelist() == ["afterturn-memory/SKILL.md"]
    assert "afterturn-memory" in b.run("skill", "list")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: home init, agent links, MCP commands, two-machine note and handoff sync, index kept out of Git, skill export.")
