"""Editor acceptance: use the vault the way Obsidian does, without Obsidian.

Writes the files Obsidian writes: rewritten properties, notes without
frontmatter, moved and renamed notes, and its own `.obsidian` folder.
"""
import json
from pathlib import Path
import re
import tempfile
from urllib.parse import unquote

from doctor import doctor
from home import Machine
from support import Mcp, eventually


def run(base: Path):
    machine = Machine(base, "laptop")
    machine.run("home", "init", machine.home)
    machine.run("project", "add", "billing")
    project = machine.home / "vault/projects/billing"

    with machine.serve() as server:
        mcp = Mcp(server.url, "claude")
        save = lambda **args: mcp.call("note_save", project_id="billing", **args)

        # Names can be read in a file list and stay when the title changes.
        note = save(kind="note", title="Ödeme isteği (v2) [taslak]", markdown="Body.")
        assert re.fullmatch(r"notes/odeme-istegi-v2-taslak-[0-9a-f]{8}\.md", note["path"]), note["path"]
        renamed = save(kind="note", title="Other", markdown="Body.", path=note["path"], revision=note["revision"])
        assert renamed["path"] == note["path"]
        old = save(kind="decision", title="Retry twice", markdown="Why.", decision={"status": "accepted"})
        new = save(kind="decision", title="Retry [once]", markdown="Why.", decision={"status": "accepted"})
        old = save(kind="decision", title="Retry twice", markdown="Why.", path=old["path"], revision=old["revision"],
                   decision={"status": "superseded", "superseded_by": new["path"]})

        # A handoff links to its records in a way every Markdown editor follows.
        plain = project / "notes/My note (2).md"
        plain.write_text("# Written in Obsidian\n\nSee [[Retry twice]].\n")
        eventually(lambda: mcp.call("note_read", project_id="billing", path="notes/My note (2).md"))
        handoff = mcp.call("handoff_save", project_id="billing", agent="Claude", goal="Fix retries", changes="Done.",
                           next_step="Ship.", records=[new["path"], "notes/My note (2).md"],
                           learned=[{"title": "B is second", "text": "x"}, {"title": "A is first", "text": "y"}])
        assert re.fullmatch(r"\d{4}-\d\d-\d\d-fix-retries-[0-9a-f]{8}", handoff["id"]), handoff["id"]
        file = project / f"handoffs/{handoff['id']}.md"
        links = re.findall(r"^- \[(.*)\]\((.*)\)$", file.read_text(), re.M)
        assert [title for title, _ in links] == [r"Retry \[once\]", "Written in Obsidian"], links
        assert all((file.parent / unquote(target)).is_file() for _, target in links), links

        # A note without frontmatter is a record; its title is its heading.
        hits = eventually(lambda: mcp.call("note_search", project_id="billing", query="Written in Obsidian")["notes"], 5)
        assert hits[0]["title"] == "Written in Obsidian", hits

        # Properties edited in Obsidian: quotes change, tags appear, an emptied list has no value.
        decision = project / new["path"]
        decision.write_text(decision.read_text().replace("status: accepted", "status: proposed\nrelated:\nfiles: src/retry.rs\ntags:\n  - money"))
        read = mcp.call("note_read", project_id="billing", path=new["path"])
        assert read["decision"]["status"] == "proposed" and read["files"] == ["src/retry.rs"], read
        saved = save(kind="decision", title="Retry [once]", markdown="Edited.", path=new["path"], revision=read["revision"])
        assert saved["decision"]["status"] == "proposed" and "- money" in decision.read_text()

        # Doctor names what Obsidian made or moved out of Afterturn's sight.
        assert "every Markdown file in the vault is read" in doctor(machine)[1]
        (machine.home / "vault/Untitled.md").write_text("lost")
        (project / "notes/ideas").mkdir()
        (project / "notes/ideas/deep.md").write_text("lost")
        (project / "notes/What now?.md").write_text("lost")
        decision.rename(project / "decisions/Retry once.md")
        text = doctor(machine)[1]
        for expected in ("Untitled.md", "projects/billing/notes/ideas/deep.md", "notes/What now?.md",
                         f"{old['path']}: superseded_by names {new['path']}", f"records names {new['path']}"):
            assert expected in text, f"{expected!r} missing from:\n{text}"
        assert "My note (2).md\n" not in text

    # Obsidian's own folders stay on this computer, also in a home from before.
    ignore = machine.home / ".gitignore"
    assert ".obsidian/\n" in ignore.read_text()
    source = (Path(__file__).parents[1] / "src/home.rs").read_text().split("const OLD_GITIGNORE", 1)[1]
    ignore.write_text(re.search(r'"\\\n(.*?)";', source, re.S)[1])
    for folder in (machine.home / "vault", machine.home, project):
        (folder / ".obsidian/plugins/x").mkdir(parents=True)
        (folder / ".obsidian/app.json").write_text("{}")
        (folder / ".obsidian/plugins/x/data.json").write_text(json.dumps({"token": "x"}))
    (machine.home / "vault/.trash").mkdir()
    (machine.home / "vault/.trash/gone.md").write_text("gone")
    machine.run("sync")
    tracked = machine.git("ls-files")
    assert ".obsidian" not in tracked and ".trash" not in tracked, tracked
    assert "Untitled.md" in tracked and ".obsidian/\n" in ignore.read_text()

    # An owner who wants the settings to travel removes the line, and it stays removed.
    ignore.write_text(ignore.read_text().replace(".obsidian/\n", ""))
    machine.run("sync")
    assert "vault/.obsidian/app.json" in machine.git("ls-files")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        run(Path(folder).resolve())
    print("Obsidian acceptance passed.")
