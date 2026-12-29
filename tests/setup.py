"""First use: the setup guide's repository step, and opening the macOS app.

The app part runs the real binary inside an .app folder. Stand-ins take the place
of macOS dialogs, the browser and the service manager.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from urllib.error import HTTPError

from home import Machine
from support import BIN, api, eventually, request

# Afterturn.app reads the port from the home, so this uses the default one.
PORT = 8765


def post(url: str, route: str, body: dict):
    headers = {"Content-Type": "application/json", "Origin": url}
    try:
        return 200, json.loads(request(url + "/api" + route, body, headers)[2])
    except HTTPError as error:
        return error.code, json.loads(error.read())


def bare(path: Path) -> Path:
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(path)], check=True)
    return path


def guide(base: Path) -> Path:
    remote = bare(base / "remote.git")
    mac = Machine(base, "first")
    mac.run("home", "init", mac.home)
    with mac.serve() as server:
        before = api(server.url, "/setup")
        assert before["remote"] is None and before["identity"] and before["command"] == "afterturn", before
        code, answer = post(server.url, "/setup/remote", {"url": "ext::sh -c id"})
        assert code == 409 and "Paste the repository's address" in answer["error"], answer
        code, answer = post(server.url, "/setup/remote", {"url": str(base / "missing.git")})
        assert code == 409 and "could not open" in answer["error"], answer
        assert api(server.url, "/setup")["remote"] is None

        code, answer = post(server.url, "/setup/remote", {"url": str(remote)})
        assert code == 200 and answer["synced_at"] and not answer["error"], answer
        assert api(server.url, "/setup")["remote"] == str(remote)
        assert mac.git("rev-parse", "HEAD") == mac.git("ls-remote", "origin", "main").split()[0] + "\n"

        notes = mac.home / "vault/projects/personal/notes"
        notes.mkdir(exist_ok=True)
        (notes / "hello.md").write_text("# Hello\n\nFrom the first computer.\n")
        code, answer = post(server.url, "/sync", {})
        assert code == 200, answer
        assert "hello.md" in mac.git("ls-tree", "-r", "--name-only", "origin/main")

        # A page from elsewhere cannot connect a repository.
        try:
            request(server.url + "/api/setup/remote", {"url": str(remote)},
                    {"Content-Type": "application/json", "Origin": "https://example.test"})
            raise AssertionError("a foreign origin was accepted")
        except HTTPError as error:
            assert error.code == 403

    other = Machine(base, "occupied")
    other.run("home", "init", other.home)
    with other.serve() as server:
        code, answer = post(server.url, "/setup/remote", {"url": str(remote)})
        assert code == 409 and "not empty" in answer["error"], answer
        assert not other.git("remote").strip()
    return remote


class App:
    """A computer where Afterturn.app is opened from Finder."""

    def __init__(self, base: Path, name: str, answers: list[str]):
        self.machine = Machine(base, name)
        user = self.machine.user
        macos = user / "Applications/Afterturn.app/Contents/MacOS"
        macos.mkdir(parents=True)
        self.exe = macos / "afterturn"
        shutil.copy2(BIN, self.exe)
        self.said, self.opened = user / "said", user / "opened"
        (user / "answers").write_text("".join(a + "\n" for a in answers))
        tools = user / "bin"
        tools.mkdir()
        self.tool(tools / "osascript", f"""
printf '%s\\n' "$@" >> '{self.said}'
line=$(head -n 1 '{user}/answers'); sed -i 1d '{user}/answers'
[ -n "$line" ] || exit 1
printf '%s\\n' "$line" """)
        self.tool(tools / "open", f"echo \"$1\" >> '{self.opened}'")
        service = f"""
if [ -f '{user}/pid' ]; then kill "$(cat '{user}/pid')" 2>/dev/null; sleep 0.3; fi
nohup '{self.exe}' serve --sync --port {PORT} > '{user}/serve.log' 2>&1 &
echo $! > '{user}/pid'"""
        self.tool(tools / "systemctl", f"case \"$*\" in *enable*) {service};; esac")
        self.env = {**self.machine.env, "PATH": f"{tools}:{os.environ['PATH']}",
                    "XDG_CONFIG_HOME": str(user / ".config")}
        self.pid = user / "pid"

    @staticmethod
    def tool(path: Path, body: str):
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def open(self):
        return subprocess.run([self.exe], env=self.env, stdin=subprocess.DEVNULL, text=True,
                              capture_output=True, timeout=90)

    def stop(self):
        if self.pid.exists():
            subprocess.run(["kill", self.pid.read_text().strip()], check=False)


def app(base: Path, remote: Path):
    second = App(base, "second", ["Use my repository", str(remote)])
    try:
        result = second.open()
        assert result.returncode == 0, result.stderr + second.said.read_text()
        assert second.opened.read_text() == f"http://127.0.0.1:{PORT}/setup\n"
        assert (second.machine.home / "vault/projects/personal/notes/hello.md").is_file()
        state = eventually(lambda: api(f"http://127.0.0.1:{PORT}", "/setup"))
        assert state["app"] and state["command"] == str(second.exe) and state["remote"] == str(remote), state
        # Opened again, it asks nothing and shows Today.
        assert second.open().returncode == 0
        assert second.opened.read_text().splitlines()[1] == f"http://127.0.0.1:{PORT}/"
        assert second.said.read_text().count("Is this your first computer") == 1
    finally:
        second.stop()

    fresh = App(base, "fresh", ["Start new"])
    try:
        assert fresh.open().returncode == 0, fresh.said.read_text()
        assert (fresh.machine.home / "afterturn.toml").is_file()
    finally:
        fresh.stop()

    empty = App(base, "empty", ["Use my repository", str(bare(base / "empty.git"))])
    try:
        assert empty.open().returncode == 0, empty.said.read_text()
        assert empty.machine.git("ls-remote", "origin", "main").strip(), "a new home was not pushed"
    finally:
        empty.stop()

    quits = App(base, "quits", ["Quit"])
    assert quits.open().returncode == 0
    assert not quits.machine.home.exists() and not quits.opened.exists()

    stranger = base / "stranger"
    subprocess.run(["git", "clone", "-q", str(bare(base / "stranger.git")), str(stranger)], check=True, capture_output=True)
    (stranger / "readme.md").write_text("Not a home\n")
    git = ["git", "-C", str(stranger), "-c", "user.name=T", "-c", "user.email=t@example.test"]
    subprocess.run([*git, "add", "-A"], check=True)
    subprocess.run([*git, "commit", "-qm", "Start"], check=True)
    subprocess.run([*git, "push", "-q", "origin", "HEAD:main"], check=True)
    wrong = App(base, "wrong", ["Use my repository", str(base / "stranger.git"), "OK"])
    assert wrong.open().returncode != 0
    assert "does not hold an Afterturn home" in wrong.said.read_text()
    assert not wrong.machine.home.exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="afterturn-setup-") as folder:
        base = Path(folder).resolve()
        app(base, guide(base))
    print("PASS: setup guide connects and syncs a repository; the app starts new, joins an existing home and refuses others.")
