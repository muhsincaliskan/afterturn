"""Automatic handoff acceptance: run the installed hooks the way agents do.

Uses real checkouts, a real Afterturn service for handoff_save and the exact
commands that `afterturn hooks --apply` writes.
"""
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.error import HTTPError

from home import Machine
from support import Mcp, api, create_repo, git, request


def commit(repo: Path, name: str, message: str):
    (repo / name).write_text(message + "\n")
    git(repo, "add", name)
    git(repo, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-m", message)


def hook(machine: Machine, command: str, cwd: Path, session: str, **extra):
    result = subprocess.run(["sh", "-c", command], env={**machine.env, **extra.pop("env", {})}, cwd=cwd, text=True,
                            input=json.dumps({"session_id": session, "cwd": str(cwd), **extra}), capture_output=True)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout) if result.stdout.strip() else None


def run(base: Path):
    machine = Machine(base, "laptop")
    machine.run("home", "init", machine.home)
    repo, other = base / "billing", base / "unrelated"
    create_repo(repo)
    create_repo(other)
    machine.run("project", "add", "billing", "--name", "Billing API")
    # A synced project gets its checkout on this computer without repeating the name.
    machine.run("project", "add", "billing", "--repo", repo)

    # Claude's own settings survive, and nothing is written without --apply.
    settings = machine.user / ".claude/settings.json"
    settings.parent.mkdir(exist_ok=True)
    settings.write_text('{"model": "opus"}\n')
    assert "would add hooks" in machine.run("hooks")
    assert settings.read_text() == '{"model": "opus"}\n'
    assert "hooks added" in machine.run("hooks", "--apply")
    assert "would add" not in machine.run("hooks")
    claude = json.loads(settings.read_text())
    assert claude["model"] == "opus"
    start, stop = (claude["hooks"][event][0]["hooks"][0]["command"] for event in ("SessionStart", "Stop"))
    codex = json.loads((machine.user / ".codex/hooks.json").read_text())["hooks"]
    copilot = json.loads((machine.user / ".copilot/hooks/afterturn.json").read_text())["hooks"]

    # Outside a registered checkout the hooks stay silent.
    assert hook(machine, start, other, "s0") is None
    commit(other, "a.txt", "Unrelated work")
    assert hook(machine, stop, other, "s0") is None

    first = hook(machine, start, repo, "s1")["hookSpecificOutput"]
    assert first["hookEventName"] == "SessionStart"
    assert "`billing`" in first["additionalContext"] and "No handoff" in first["additionalContext"]

    # No request while nothing changed; one request once the session did work.
    assert hook(machine, stop, repo, "s1", stop_hook_active=False) is None
    (repo / "readme.md").write_text("# Changed\n")
    asked = hook(machine, stop, repo, "s1", stop_hook_active=False)
    assert asked["decision"] == "block" and 'project_id "billing"' in asked["reason"]
    assert hook(machine, stop, repo, "s1", stop_hook_active=True) is None
    (repo / "readme.md").write_text("# Changed again\n")
    assert hook(machine, stop, repo, "s1", stop_hook_active=False) is None, "asked again within the interval"

    with machine.serve() as server:
        mcp = Mcp(server.url, "claude")
        old = mcp.call("note_save", project_id="billing", kind="decision", title="Retry forever", markdown="Old.")
        new = mcp.call("note_save", project_id="billing", kind="decision", title="Retry with keys",
                       markdown="New.", decision={"status": "accepted"})
        mcp.call("note_save", project_id="billing", kind="decision", title="Retry forever", markdown="Old.",
                 path=old["path"], revision=old["revision"],
                 decision={"status": "superseded", "superseded_by": new["path"]})

        # Only the Personal note marked in the dashboard reaches sessions.
        mcp.call("note_save", project_id="personal", kind="note", title="Doctor", markdown="PrivateMarker on Tuesday.")
        given = mcp.call("note_save", project_id="personal", kind="note", title="Language", markdown="# Rules\n\nAnswer in Turkish.")
        share = f"{server.url}/api/projects/personal/share"
        body = {"path": given["path"], "revision": given["revision"], "shared": True}
        request(share, body, {"Content-Type": "application/json", "Origin": server.url})
        assert mcp.call("note_search", query="PrivateMarker")["notes"] == []
        assert mcp.call("note_search", query="Turkish")["notes"][0]["project_id"] == "personal"

        # A handoff the agent saves on its own means it is not asked.
        hook(machine, start, repo, "s2")
        commit(repo, "keys.txt", "Add key store")
        mcp.call("handoff_save", project_id="billing", agent="Claude", goal="Retry-safe billing",
                 changes="Added the key store.", verification={"command": "make test", "result": "4 passed"},
                 next_step="Expire old keys.",
                 learned=[{"title": "The provider retries on its own", "text": "After 30 seconds."},
                          {"title": "Staging has no cache", "text": "Timings differ."}])
        waiting = api(server.url, "/today")["suggestions"]
        assert [item["title"] for item in waiting] == ["The provider retries on its own", "Staging has no cache"]
        # Only the dashboard can decide: no MCP tool does, and other origins are refused.
        url = f"{server.url}/api/projects/billing/learned/{waiting[0]['id']}"
        try:
            request(url, {"action": "keep"}, {"Content-Type": "application/json"})
            raise AssertionError("kept without the dashboard's origin")
        except HTTPError as error:
            assert error.code == 403
        request(url, {"action": "keep"}, {"Content-Type": "application/json", "Origin": server.url})
        assert hook(machine, stop, repo, "s2", stop_hook_active=False) is None

    # The service is stopped here. Another agent still picks the work up.
    commit(repo, "expiry.txt", "Expire keys after a day")
    context = hook(machine, codex["SessionStart"][0]["hooks"][0]["command"], repo, "s3")["hookSpecificOutput"]["additionalContext"]
    for expected in ("Retry-safe billing", "Expire old keys.", "4 passed", "not checked by Afterturn",
                     "1 commit since the handoff", "Expire keys after a day", "Retry with keys", new["path"],
                     "The provider retries on its own", "> Answer in Turkish."):
        assert expected in context, f"{expected!r} missing from:\n{context}"
    assert "PrivateMarker" not in context and "Doctor" not in context, "an unmarked Personal note reached an agent"
    assert "Staging has no cache" not in context, "an unreviewed suggestion reached an agent"
    assert "Retry forever" not in context, "a superseded decision was offered as current"

    # Copilot has its own output shape. A linked worktree belongs to the same project.
    worktree = base / "billing-worktree"
    git(repo, "worktree", "add", str(worktree), "-b", "side")
    (worktree / "nested").mkdir()
    reply = hook(machine, copilot["sessionStart"][0]["bash"], worktree / "nested", "s4")
    assert "Retry-safe billing" in reply["additionalContext"]
    commit(worktree, "side.txt", "Side work")
    assert hook(machine, copilot["agentStop"][0]["bash"], worktree, "s4", env={"AFTERTURN_HOOKS": "off"}) is None
    assert hook(machine, copilot["agentStop"][0]["bash"], worktree, "s4")["decision"] == "block"

    # A broken input or home never blocks the agent.
    broken = subprocess.run(["sh", "-c", stop], env=machine.env, input="not json", text=True, capture_output=True)
    assert broken.returncode == 0 and not broken.stdout and "afterturn hook:" in broken.stderr

    assert "hooks removed" in machine.run("hooks", "--remove", "--apply")
    assert json.loads(settings.read_text()) == {"model": "opus"}


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: hook setup and removal, project from checkout or worktree, session context, handoff request once per change, agent-saved handoff, silent outside projects.")
