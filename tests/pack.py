"""Chosen context on another computer: a pack, skills in every agent, and a home with only some projects."""
from pathlib import Path
import subprocess
import tempfile
import zipfile

from cloud import bare, fails
from home import Machine
from support import Mcp, create_repo

AGENTS = (".claude", ".codex", ".copilot")


def skill(folder: Path, text: str) -> Path:
    (folder / "scripts").mkdir(parents=True, exist_ok=True)
    (folder / "SKILL.md").write_text(f"---\nname: {folder.name}\ndescription: d\n---\n{text}\n")
    (folder / "scripts/run.sh").write_text("#!/bin/sh\necho ran\n")
    (folder / "scripts/run.sh").chmod(0o755)
    return folder


def in_agents(machine: Machine, name: str) -> list:
    return [(machine.user / agent / "skills" / name / "SKILL.md").is_file() for agent in AGENTS]


def run(base: Path):
    laptop, desk = Machine(base, "laptop"), Machine(base, "desk")
    for machine in (laptop, desk):
        machine.run("home", "init", machine.home)

    # One import serves all three agents, but only where the home was linked before.
    source = base / "own"
    assert "Run afterturn link" in laptop.run("skill", "import", skill(source / "early", "v1"))
    assert in_agents(laptop, "early") == [False] * 3
    laptop.run("link")
    assert "linked" in laptop.run("skill", "import", skill(source / "review", "v1"))
    assert in_agents(laptop, "review") == [True] * 3
    desk.run("link")

    # Computers that share a home get a new skill with the sync.
    remote = bare(base / "home.git")
    laptop.git("remote", "add", "origin", str(remote))
    laptop.run("sync")
    twin = Machine(base, "twin")
    subprocess.run(["git", "clone", "-q", str(remote), str(twin.home)], env=twin.env, check=True)
    twin.run("home", "use", twin.home)
    twin.run("link", "--agent", "codex")
    laptop.run("skill", "import", skill(source / "later", "v1"))
    laptop.run("sync")
    twin.run("sync")
    assert in_agents(twin, "later") == [False, True, False], "an agent that was not linked was touched"
    mine = twin.user / ".codex/skills/own-one"
    skill(mine, "mine")
    laptop.run("skill", "import", skill(source / "own-one", "home's"))
    laptop.run("sync")
    twin.run("sync")
    assert "mine" in (mine / "SKILL.md").read_text()

    # Two homes that share nothing.
    code = base / "billing"
    create_repo(code)
    (code / "demo.html").write_text("<p>Demo</p>\n")
    laptop.run("project", "add", "billing", "--name", "Billing API", "--repo", code)
    vault = laptop.home / "vault/projects"
    (vault / "billing/assets").mkdir(parents=True)
    for name in ("flow map.svg", "flow map.drawio", "unrelated.svg"):
        (vault / "billing/assets" / name).write_text("<svg></svg>\n")
    with laptop.serve() as server:
        mcp = Mcp(server.url, "claude")

        def save(title, text, project="billing", kind="decision", **extra):
            return mcp.call("note_save", project_id=project, kind=kind, title=title, markdown=text, **extra)

        new = save("Provider keys", "Newer.")
        old = save("Payment keys", "![Flow](../assets/flow%20map.svg)",
                   decision={"status": "superseded", "superseded_by": new["path"]})
        other = save("Unrelated", "UnrelatedMarker")
        demo = mcp.call("artifact_save", project_id="billing", title="Demo", description="Page.", file="demo.html",
                        records=[old["path"]], keep_in="afterturn")
        style = save("Style", "Short.", "personal", "note")
    style_file = vault / "personal" / style["path"]
    style_file.write_text(style_file.read_text().replace("---\n", "---\ngive_to_agents: true\n", 1))

    # One decision brings its replacement, demo and drawing, and nothing else.
    pack = base / "one.zip"
    laptop.run("pack", "--record", "payment keys", "--record", "Style", "--skill", "review", "--out", pack)
    names = set(zipfile.ZipFile(pack).namelist())
    root = "projects/billing/"
    assert {root + old["path"], root + new["path"], root + demo["path"], root + "assets/flow map.svg",
            root + "assets/flow map.drawio", "skills/review/scripts/run.sh"} <= names
    assert root + other["path"] not in names and root + "assets/unrelated.svg" not in names
    assert any(name.endswith("/demo.html") for name in names)

    target = desk.home / "vault/projects"
    assert "Nothing was written" in desk.run("unpack", pack)
    assert not (target / "billing").exists() and "billing" not in desk.run("project", "list")
    desk.run("unpack", pack, "--apply")
    assert (target / "billing" / old["path"]).read_bytes() == (vault / "billing" / old["path"]).read_bytes()
    assert "Billing API" in desk.run("project", "list")
    assert in_agents(desk, "review") == [True] * 3
    ran = subprocess.run([desk.user / ".codex/skills/review/scripts/run.sh"], text=True, capture_output=True, check=True)
    assert ran.stdout == "ran\n"
    assert "give_to_agents" not in (target / "personal" / style["path"]).read_text()
    with desk.serve() as server:
        there = Mcp(server.url, "codex").call("artifact_read", project_id="billing", path=demo["path"])
        assert there["copy_state"] == "same" and there["records"][0]["title"] == "Payment keys"
    assert "0 new, 0 different" in desk.run("unpack", pack, "--apply"), "a second run changes nothing"

    # What was edited there stays, unless replacing is asked for.
    edited = target / "billing" / old["path"]
    edited.write_text(edited.read_text() + "\nDesk edit\n")
    out = desk.run("unpack", pack, "--apply")
    assert "1 different" in out and "Desk edit" in edited.read_text()
    desk.run("unpack", pack, "--apply", "--replace")
    assert "Desk edit" not in edited.read_text()

    # A whole project, wrong names, secrets and a damaged pack.
    laptop.run("pack", "--project", "billing", "--out", base / "all.zip")
    assert root + other["path"] in zipfile.ZipFile(base / "all.zip").namelist()
    for args, message in ((["--record", "Nothing like it"], "No note or decision"), (["--project", "nope"], "Unknown project"),
                          (["--skill", "nope"], "No skill"), ([], "Choose what to pack")):
        assert message in fails(laptop, "pack", *args, "--out", base / "x.zip")
    (vault / "billing/notes").mkdir(exist_ok=True)
    (vault / "billing/notes/leak.md").write_text("password: hunter2-hunter2\n")
    assert "notes/leak.md:1" in fails(laptop, "pack", "--project", "billing", "--out", base / "x.zip")
    assert not (base / "x.zip").exists()
    with zipfile.ZipFile(base / "bad.zip", "w") as bad:
        bad.writestr("afterturn-pack.json", '{"version": 1, "projects": {}}')
        bad.writestr("skills/../../../escaped.md", "x")
    assert "unexpected file" in fails(desk, "unpack", base / "bad.zip", "--apply")

    # Over Git instead: another computer uses the cloud memory as its home.
    (vault / "billing/notes/leak.md").unlink()
    laptop.run("project", "add", "private", "--name", "Private work")
    selected = bare(base / "selected.git")
    laptop.run("cloud", "init", "--url", selected)
    laptop.run("cloud", "add", "billing")
    laptop.run("sync")
    office = Machine(base, "office")
    subprocess.run(["git", "clone", "-q", str(selected), str(office.home)], env=office.env, check=True)
    office.run("home", "use", office.home)
    office.run("link")
    assert in_agents(office, "review") == [True] * 3 and "private" not in office.run("project", "list")
    with office.serve() as server:
        mcp = Mcp(server.url, "copilot")
        assert mcp.call("note_search", project_id="billing", query="UnrelatedMarker")["notes"]
        mcp.call("handoff_save", project_id="billing", agent="Copilot", goal="Office work", changes="c", next_step="n")
    office.run("sync")
    laptop.run("sync")
    with laptop.serve() as server:
        assert Mcp(server.url, "claude").call("handoff_latest", project_id="billing")["handoff"]["agent"] == "Copilot"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: skills reach every linked agent, one decision travels with its context, nothing here is overwritten, a second home follows chosen projects.")
