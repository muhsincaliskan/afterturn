"""Demos and pictures as memory: cards, versions, moving a file into Afterturn, a second computer."""
from base64 import b64decode
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.error import HTTPError
from urllib.parse import urlencode

from home import Machine
from hooks import commit, hook
from support import ROOT, Mcp, api, create_repo, git, request_bytes

DEMO = "<!doctype html>\n<title>Checkout</title>\n<p>First layout</p>\n"


def refuse(call, expected):
    try:
        call()
    except RuntimeError as error:
        assert expected in str(error), str(error)
    else:
        raise AssertionError(f"accepted, expected: {expected}")


def run(base: Path):
    remote = base / "home.git"
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(remote)], check=True)
    machine = Machine(base, "laptop")
    machine.run("home", "init", machine.home)
    machine.git("remote", "add", "origin", str(remote))
    repo = base / "billing"
    create_repo(repo)
    (repo / "demos").mkdir()
    commit(repo, "demos/checkout.html", DEMO)
    machine.run("project", "add", "billing", "--name", "Billing API", "--repo", repo)
    machine.run("hooks", "--apply")
    settings = json.loads((machine.user / ".claude/settings.json").read_text())
    start = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]

    with machine.serve() as server:
        claude, codex = Mcp(server.url, "claude"), Mcp(server.url, "codex")

        def save(client=claude, **extra):
            return client.call("artifact_save", project_id="billing", **extra)

        def read(card, client=codex, **extra):
            return client.call("artifact_read", project_id="billing", path=card["path"], **extra)

        # One agent saves the demo with its decision, the other one finds both.
        decision = claude.call("note_save", project_id="billing", kind="decision", title="One-page checkout",
                               markdown="Fewer steps.", decision={"status": "accepted"})
        demo = save(title="Checkout demo", description="Single column layout, zebra variant.",
                    file="./demos/checkout.html", records=[decision["path"]])
        assert demo["kept_in"] == "repo" and demo["repo_state"] == "same" and demo["commit"]
        [found] = codex.call("artifact_search", project_id="billing", query="zebra")["artifacts"]
        assert Path(found["open_at"]).read_text() == (repo / "demos/checkout.html").read_text()
        assert found["records"][0]["title"] == "One-page checkout" and found["records"][0]["status"] == "accepted"
        beside = codex.call("note_search", project_id="billing", query="zebra")
        assert beside["notes"] == [] and beside["artifacts"][0]["path"] == demo["path"]
        assert codex.call("note_read", project_id="billing", path=decision["path"])["artifacts"][0]["path"] == demo["path"]
        assert api(server.url, "/projects/billing/search", q="zebra")["notes"] == []
        card = (machine.home / "vault/projects/billing" / demo["path"]).read_text()
        assert "repo_file: demos/checkout.html" in card and "First layout" not in card

        # An edit shows until someone records the new content.
        (repo / "demos/checkout.html").write_bytes(DEMO.replace("\n", "\r\n").encode() + b"\r\n")
        assert read(demo)["repo_state"] == "same", "line endings alone are not a change"
        (repo / "demos/checkout.html").write_text(DEMO.replace("First", "Second"))
        assert read(demo)["repo_state"] == "changed"
        renamed = save(path=demo["path"], revision=demo["revision"], title="Checkout page demo")
        assert renamed["repo_state"] == "changed", "a new title does not vouch for new content"
        refuse(lambda: save(path=demo["path"], revision=renamed["revision"], keep_in="afterturn"), "differs")
        refuse(lambda: save(path=demo["path"], revision=demo["revision"], title="x"), "changed")
        demo = save(path=demo["path"], revision=renamed["revision"], file="demos/checkout.html")
        assert demo["repo_state"] == "same" and demo["records"], "an update dropped the decision"

        # Files outside the repository, and a second card for one file, are refused.
        (base / "secret.txt").write_text("x")
        new = {"title": "X", "description": "X"}
        refuse(lambda: save(**new, file="../secret.txt"), "relative to the repository root")
        refuse(lambda: save(**new, file=str(base / "secret.txt")), "not in the project's repository")
        refuse(lambda: save(**new, file=".git/config"), "Git data")
        refuse(lambda: save(**new, file="demos/none.html"), "not found")
        refuse(lambda: save(**new, file="demos/checkout.html"), demo["path"])
        refuse(lambda: save(**new, file="readme.md", records=["decisions/none.md"]), "decisions/none.md")
        refuse(lambda: claude.call("artifact_save", project_id="personal", **new, file="a"), "Personal")

        # The next version takes over, and the older one leads to it.
        (repo / "demos/checkout-2.html").write_text(DEMO.replace("First", "Third"))
        second = save(codex, title="Checkout demo 2", description="Two columns.", file="demos/checkout-2.html",
                      records=[decision["path"]], replaces=demo["path"])
        assert second["replaced"] == [demo["path"]] and "latest" not in second
        assert read(demo)["latest"] == second["path"]
        listed = codex.call("artifact_search", project_id="billing")["artifacts"]
        assert [card["path"] for card in listed] == [second["path"]]
        refuse(lambda: save(**new, file="readme.md", replaces=demo["path"]), "already replaced")
        both = codex.call("note_read", project_id="billing", path=decision["path"])["artifacts"]
        assert [card["path"] for card in both] == [second["path"], demo["path"]]

        # A file from a linked worktree counts as the project's.
        tree = base / "tree"
        git(repo, "worktree", "add", str(tree), "-b", "feat/look")
        picture = (ROOT / "tests/fixtures/module-boundaries.png").read_bytes()
        (tree / "look.png").write_bytes(picture)
        look = save(title="Look", description="Picture of the page.", file=str(tree / "look.png"))
        assert look["repo_file"] == "look.png" and look["repo_state"] == "missing" and "open_at" not in look
        (repo / "look.png").write_bytes(picture)
        parts = codex.tool_result("artifact_read", project_id="billing", path=look["path"], content=True)["content"]
        assert json.loads(parts[0]["text"])["repo_state"] == "same"
        assert parts[1]["type"] == "image" and b64decode(parts[1]["data"]) == picture

        # The dashboard gets the same cards, and a page it can show without trusting it.
        cards = {card["path"]: card for card in api(server.url, "/projects/billing/artifacts")["artifacts"]}
        assert set(cards) == {second["path"], look["path"]} and cards[second["path"]]["mime_type"] == "text/html"
        assert api(server.url, "/projects/billing/artifacts", q="picture")["artifacts"][0]["path"] == look["path"]

        card = api(server.url, "/projects/billing/artifacts/card", path=demo["path"])
        assert card["latest"] == second["path"] and "content" not in card

        def fetch(path):
            return request_bytes(f"{server.url}/api/projects/billing/artifacts/file?{urlencode({'path': path})}")

        _, headers, body = fetch(second["path"])
        assert headers.get_content_type() == "text/html" and b"Third layout" in body
        policy = headers["Content-Security-Policy"]
        assert policy.startswith("sandbox allow-scripts; default-src 'none'") and "allow-same-origin" not in policy
        assert fetch(look["path"])[2] == picture
        for path, status in (("artifacts/none.md", 404), ("../../secret.txt", 400), (decision["path"], 400)):
            try:
                fetch(path)
                raise AssertionError(f"served {path}")
            except HTTPError as error:
                assert error.code == status, (path, error.code)

        # On request the file moves into Afterturn. The original stays, and the card says which one counts.
        moved = save(path=second["path"], revision=second["revision"], keep_in="afterturn")
        assert moved["path"] == second["path"] and moved["kept_in"] == "afterturn"
        assert moved["repo_state"] == moved["copy_state"] == "same"
        assert (repo / "demos/checkout-2.html").is_file()
        copy = Path(moved["open_at"])
        assert copy.is_relative_to((machine.home / "vault").resolve())
        (repo / "demos/checkout-2.html").write_text("<p>Fourth layout</p>\n")
        drifted = read(moved)
        assert drifted["repo_state"] == "changed" and drifted["copy_state"] == "same"
        assert Path(drifted["open_at"]) == copy
        refuse(lambda: save(path=moved["path"], revision=moved["revision"], keep_in="repo"), "differs")
        newer = save(path=moved["path"], revision=moved["revision"], file="demos/checkout-2.html")
        assert "Fourth" in Path(newer["open_at"]).read_text() and "Third" in copy.read_text()
        back = save(path=newer["path"], revision=newer["revision"], keep_in="repo")
        assert back["kept_in"] == "repo" and Path(back["open_at"]) == (repo / "demos/checkout-2.html").resolve()
        moved = save(path=back["path"], revision=back["revision"], keep_in="afterturn")

        # A credential must not reach the synced home, and a large file must not swell it.
        (repo / "keys.html").write_text("<script>password = 'Tr0ub4dor1x'</script>\n")
        refuse(lambda: save(**new, file="keys.html", keep_in="afterturn"), "password or token")
        (repo / "big.bin").write_bytes(b"\0" * (9 * 1024 * 1024))
        refuse(lambda: save(**new, file="big.bin", keep_in="afterturn"), "8 MiB")
        machine.run("sync")

    # A new session hears about the latest version only.
    text = hook(machine, start, repo, "s1")["hookSpecificOutput"]["additionalContext"]
    assert "Checkout demo 2" in text and "Checkout page demo" not in text

    # Another computer without the repository opens what was moved, and knows what it lacks.
    cloud = Machine(base, "cloud")
    subprocess.run(["git", "clone", "-q", str(remote), str(cloud.home)], env=cloud.env, check=True)
    cloud.run("home", "use", cloud.home)
    with cloud.serve() as server:
        agent = Mcp(server.url, "cloud")
        there = agent.call("artifact_read", project_id="billing", path=moved["path"])
        assert there["copy_state"] == "same" and there["repo_state"] == "unknown"
        parts = agent.tool_result("artifact_read", project_id="billing", path=moved["path"], content=True)["content"]
        assert "Fourth layout" in parts[1]["resource"]["text"] and parts[1]["resource"]["mimeType"] == "text/html"
        assert "open_at" not in agent.call("artifact_read", project_id="billing", path=look["path"])
        refuse(lambda: agent.tool_result("artifact_read", project_id="billing", path=look["path"], content=True),
               "not on the computer")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: files get cards with decisions and versions, move into Afterturn on request, and open on a second computer.")
