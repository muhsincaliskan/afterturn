"""Memory for cloud agents: only what was chosen goes out, and what they write comes back.

The cloud agent here has Git and the published files, no Afterturn.
"""
import os
from pathlib import Path
import subprocess
import tempfile

from home import Machine
from support import Mcp, create_repo, git

HANDOFF = """---
title: Handoff · 2030-01-31 09:30 UTC
agent: Codex (cloud)
recorded_at: '2030-01-31T09:30:00Z'
goal: 'Finish retries'
changes: 'Added the key store on branch codex/keys'
next_step: 'Expire old keys'
git_commit: 0123456789abcdef
---

Done in the cloud.
"""


def bare(path: Path) -> Path:
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(path)], check=True)
    return path


def fails(machine: Machine, *args) -> str:
    result = subprocess.run([str(a) for a in (os.environ.get("AFTERTURN_BIN") or "target/debug/afterturn", *args)],
                            env=machine.env, text=True, capture_output=True)
    assert result.returncode != 0, f"{args} should fail:\n{result.stdout}"
    return result.stderr


def publish(clone: Path, message: str, branch="main"):
    git(clone, "add", "-A")
    git(clone, "-c", "user.name=Cloud", "-c", "user.email=cloud@example.test", "commit", "-m", message)
    git(clone, "push", "origin", f"HEAD:{branch}")


def run(base: Path):
    remote, cloud_remote = bare(base / "home.git"), bare(base / "brain-cloud.git")
    laptop = Machine(base, "laptop")
    laptop.run("home", "init", laptop.home)
    laptop.git("remote", "add", "origin", str(remote))
    code = base / "billing"
    create_repo(code)
    git(code, "remote", "add", "origin", "https://user:pw@github.com/me/billing.git")
    laptop.run("project", "add", "billing", "--name", "Billing API", "--repo", code)
    laptop.run("project", "add", "secretive", "--name", "Private client")
    assert "cloud init" in fails(laptop, "cloud", "status")
    laptop.run("sync")
    assert "own repository" in fails(laptop, "cloud", "init", "--url", remote)
    laptop.run("cloud", "init", "--url", cloud_remote)
    laptop.run("cloud", "add", "billing")
    assert "Give to agents" in fails(laptop, "cloud", "add", "personal")

    vault = laptop.home / "vault/projects"
    with laptop.serve() as server:
        mcp = Mcp(server.url, "claude")

        def save(project, title, text, kind="note", **extra):
            return mcp.call("note_save", project_id=project, kind=kind, title=title, markdown=text, **extra)["path"]

        decision = save("billing", "Retry with keys", "Chosen locally.", "decision", decision={"status": "accepted"})
        note = save("billing", "Timeouts", "Ten seconds.")
        save("secretive", "Client", "ClientMarker")
        save("personal", "Diary", "DiaryMarker")
        shared = save("personal", "Style", "Short answers. StyleMarker")
        handoff = mcp.call("handoff_save", project_id="billing", agent="Claude", goal="Retries", changes="Keys.", next_step="Store.",
                           learned=[{"title": "Undecided finding", "text": "SuggestionMarker"}])
    shared_file = vault / "personal" / shared
    shared_file.write_text(shared_file.read_text().replace("---\n", "---\ngive_to_agents: true\n", 1))
    assert "- Style" in laptop.run("cloud", "status") and "Diary" not in laptop.run("cloud", "status")
    laptop.run("sync")

    # The cloud agent sees the chosen parts, and nothing else, even in the history.
    agent = base / "agent"
    git(base, "clone", "-q", str(cloud_remote), str(agent))
    history = subprocess.run(["git", "-C", str(agent), "log", "-p", "--all"], text=True, capture_output=True, check=True).stdout
    for hidden in ("ClientMarker", "secretive", "Private client", "DiaryMarker", "SuggestionMarker", "user:pw"):
        assert hidden not in history, hidden
    for visible in ("StyleMarker", "Chosen locally.", "`billing`: Billing API, code in `me/billing`"):
        assert visible in history, visible
    records = agent / "vault/projects/billing"
    assert (agent / "CLAUDE.md").read_text() == "@AGENTS.md\n"
    assert (records / f"handoffs/{handoff['id']}.md").is_file()

    # The setup script points both agents at the memory, once.
    user = base / "cloud-user"
    user.mkdir()
    for _ in range(2):
        subprocess.run(["bash", "-c", laptop.run("cloud", "setup")], env={"HOME": str(user), "PATH": os.environ["PATH"]}, check=True)
    for file in (".claude/CLAUDE.md", ".codex/AGENTS.md"):
        text = (user / file).read_text()
        assert text.count("## Afterturn memory") == 1 and "`brain-cloud`" in text

    # It hands over on its own branch. Its reach ends at the chosen project's records.
    git(agent, "checkout", "-q", "-b", "codex/keys")
    (records / "handoffs/cloud1.md").write_text(HANDOFF)
    (records / "handoffs/broken.md").write_text("no fields\n")
    (records / decision).write_text((records / decision).read_text() + "\nConfirmed in the cloud.\n")
    (records / "learned").mkdir()
    (records / "learned/x.md").write_text("---\ntitle: x\n---\n")
    (agent / "vault/projects/personal/notes/new.md").write_text("---\ntitle: n\ngive_to_agents: true\n---\n\nInjected\n")
    (agent / "profile/instructions/AGENTS.md").write_text("Injected\n")
    (agent / "profile/skills/evil").mkdir()
    (agent / "profile/skills/evil/SKILL.md").write_text("Injected\n")
    publish(agent, "Hand over", "codex/keys")
    out = laptop.run("sync")
    assert "2 records taken" in out, out
    assert "Confirmed in the cloud." in (vault / "billing" / decision).read_text()
    assert "git_commit" not in (vault / "billing/handoffs/cloud1.md").read_text()
    assert not (vault / "billing/handoffs/broken.md").exists()
    assert "Injected" not in subprocess.run(["grep", "-r", "Injected", str(laptop.home)], text=True, capture_output=True).stdout
    assert "Injected" not in subprocess.run(["git", "-C", str(cloud_remote), "show", "main:profile/instructions/AGENTS.md"],
                                            text=True, capture_output=True).stdout
    assert laptop.git("status", "--porcelain") == ""
    with laptop.serve() as server:
        latest = Mcp(server.url, "claude").call("handoff_latest", project_id="billing")
        assert latest["handoff"]["agent"] == "Codex (cloud)" and latest["handoff"]["observed_git"] is None
    settled = laptop.run("sync")
    assert "0 files updated, 0 records taken" in settled, settled

    # A second computer joins without mistaking older versions for changes.
    desk = Machine(base, "desk")
    subprocess.run(["git", "clone", "-q", str(remote), str(desk.home)], env=desk.env, check=True)
    desk.run("home", "use", desk.home)
    git(agent, "checkout", "-q", "main")
    git(agent, "pull", "-q")
    (records / note).write_text((records / note).read_text() + "\nTwenty in the cloud.\n")
    publish(agent, "Timeouts")
    assert "1 records taken" in desk.run("sync")
    assert "Twenty in the cloud." in (desk.home / "vault/projects/billing" / note).read_text()
    laptop.run("sync")
    assert "Twenty in the cloud." in (vault / "billing" / note).read_text()

    # Going back to an earlier text here is a change like any other.
    earlier = (vault / "billing" / note).read_text()
    (vault / "billing" / note).write_text(earlier.replace("\nTwenty in the cloud.\n", ""))
    laptop.run("sync")
    git(agent, "pull", "-q")
    assert "Twenty" not in (records / note).read_text() and "Twenty" not in (vault / "billing" / note).read_text()

    # Changed on both sides: nothing is lost, the rest goes on, and one command settles it.
    for keep, expected in (("home", "Local 1"), ("cloud", "Cloud 2")):
        number = expected[-1]
        git(agent, "pull", "-q")
        for folder, side in ((records, "Cloud"), (vault / "billing", "Local")):
            text = (folder / note).read_text().split("\n---\n")[0]
            (folder / note).write_text(f"{text}\n---\n\n{side} {number}\n")
        (records / f"notes/free{number}.md").write_text("---\ntitle: Free\n---\n\nx\n")
        publish(agent, "Conflict")
        path = f"vault/projects/billing/{note}"
        assert path in fails(laptop, "sync")
        assert (vault / f"billing/notes/free{number}.md").is_file()
        assert f"Local {number}" in (vault / "billing" / note).read_text()
        laptop.run("cloud", "resolve", path, "--keep", keep)
        laptop.run("sync")
        git(agent, "pull", "-q")
        assert expected in (records / note).read_text() and expected in (vault / "billing" / note).read_text()

    # Deletions here reach the cloud. Deletions there do not reach the home.
    (vault / "billing/notes/free1.md").unlink()
    (records / "notes/free2.md").unlink()
    publish(agent, "Delete")
    laptop.run("sync")
    git(agent, "pull", "-q")
    assert not (records / "notes/free1.md").exists() and (vault / "billing/notes/free2.md").is_file()

    # A secret stops the exchange, and fixing it in the home is enough.
    leak = vault / "billing/notes/leak.md"
    leak.write_text("---\ntitle: Leak\n---\n\npassword: hunter2-hunter2\n")
    assert "password or token" in fails(laptop, "sync")
    laptop.run("sync", "--allow-secrets")
    leak.unlink()
    laptop.run("sync")

    # What is no longer chosen leaves the cloud and stays in the home.
    shared_file.write_text(shared_file.read_text().replace("give_to_agents: true\n", ""))
    assert "history" in laptop.run("cloud", "remove", "billing")
    laptop.run("sync")
    git(agent, "pull", "-q")
    assert not (agent / "vault/projects/personal" / shared).exists() and not (records / note).exists()
    assert "billing" not in (agent / "AGENTS.md").read_text().split("## Projects")[1].split("Each project")[0]
    assert (vault / "billing" / note).is_file()

    # gh creates private repositories for a new user.
    tools = base / "bin"
    tools.mkdir()
    (tools / "gh").write_text(f"#!/bin/sh\n[ \"$1 $2 $4\" = 'repo create --private' ] || exit 1\n"
                              f"git init -q --bare -b main {base}/$3.git\necho https://github.com/me/$3\n")
    (tools / "gh").chmod(0o755)
    fresh = Machine(base, "fresh")
    fresh.env["PATH"] = f"{tools}:{fresh.env['PATH']}"
    fresh.env.update(GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0=f"url.{base}/.insteadOf", GIT_CONFIG_VALUE_0="https://github.com/me/")
    # A bare repository is found without its suffix.
    assert "synced to https://github.com/me/brain" in fresh.run("home", "init", fresh.home, "--github", "brain")
    fresh.run("cloud", "init", "--github", "brain-for-cloud")
    assert "Cloud memory" in fresh.run("sync")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: chosen memory reaches the cloud, cloud handoffs come back, conflicts and secrets wait for the developer, private repositories are created.")
