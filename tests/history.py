"""Links between decisions, handoffs, commits and files, and what they do to search."""
import json
from pathlib import Path
import tempfile
from urllib.error import HTTPError

from home import Machine
from hooks import commit, hook
from support import Mcp, api, create_repo, git


def run(base: Path):
    machine = Machine(base, "laptop")
    machine.run("home", "init", machine.home)
    repo = base / "billing"
    create_repo(repo)
    commit(repo, "pay.txt", "Add payments")
    git(repo, "checkout", "-b", "feat/keys")
    machine.run("project", "add", "billing", "--name", "Billing API", "--repo", repo)
    machine.run("hooks", "--apply")
    settings = json.loads((machine.user / ".claude/settings.json").read_text())
    start = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]

    with machine.serve() as server:
        mcp = Mcp(server.url, "claude")

        def save(title, markdown="About timeouts.", **extra):
            return mcp.call("note_save", project_id="billing", kind="decision", title=title, markdown=markdown, **extra)

        def find(**query):
            return mcp.call("note_search", project_id="billing", **query)["notes"]

        # The title match wins until the other decision's file is in progress.
        save("Timeouts: timeouts and more timeouts")
        keys = save("Payment keys", "First idea about timeouts.\npassword=Tr0ub4dor1x\n", files=["./src/keys.txt"],
                    decision={"status": "proposed"})
        assert keys["files"] == ["src/keys.txt"] and keys["masked_secrets"] == 1
        assert find(query="timeouts")[0]["title"].startswith("Timeouts")
        (repo / "src").mkdir()
        (repo / "src/keys.txt").write_text("key\n")
        first = find(query="timeouts")[0]
        assert first["path"] == keys["path"]
        assert first["near"] == {"file": "src/keys.txt", "reason": "names_file"}
        # A committed file stays in progress for the branch, not for the default one.
        commit(repo, "src/keys.txt", "Store keys")
        assert find(query="timeouts")[0]["path"] == keys["path"]
        # Closeness never brings in a record that the words do not match.
        assert find(query="unrelatedword") == []
        # What the caller names replaces what the checkout shows.
        assert "near" not in find(query="timeouts", files=["other.txt"])[0]
        assert [hit["path"] for hit in find(files=["src/keys.txt"])] == [keys["path"]]
        for bad in ({"files": ["a"], "query": "x"}, {"files": ["/etc/hosts"], "project_id": "billing"}, {"project_id": "billing"}):
            try:
                mcp.call("note_search", **bad)
                raise AssertionError(f"accepted {bad}")
            except RuntimeError:
                pass

        # A handoff links the records it used to the files Git saw change.
        plain = save("Expiry policy")
        handoff = mcp.call("handoff_save", project_id="billing", agent="Claude", goal="Safe retries", changes="Keys.",
                           next_step="Expiry.", records=[plain["path"]])
        assert "changed_files" not in handoff, "without an earlier handoff only uncommitted files count"
        commit(repo, "expiry.txt", "Expire keys")
        (repo / "draft.txt").write_text("draft\n")
        handoff = mcp.call("handoff_save", project_id="billing", agent="Codex", goal="Expire keys", changes="Expiry.",
                           next_step="Review.", records=[plain["path"]])
        assert sorted(handoff["changed_files"]) == ["draft.txt", "expiry.txt"]
        assert find(files=["expiry.txt"])[0]["near"]["reason"] == "changed_in_handoff"
        try:
            mcp.call("handoff_save", project_id="billing", agent="Codex", goal="x", changes="x", next_step="x",
                     records=["decisions/missing.md"])
            raise AssertionError("a handoff named a record that does not exist")
        except RuntimeError as error:
            assert "decisions/missing.md" in str(error)

        # A decision keeps its versions, one per sync, and the decision that replaced it.
        machine.run("sync")
        keys = save("Payment keys", "Second idea about timeouts.\n", path=keys["path"], revision=keys["revision"],
                    decision={"status": "accepted"})
        assert keys["files"] == ["src/keys.txt"], "an update without files dropped them"
        machine.run("sync")
        new = save("Provider keys", decision={"status": "accepted"})
        save("Payment keys", "Second idea about timeouts.\n", path=keys["path"], revision=keys["revision"],
             decision={"status": "superseded", "superseded_by": new["path"]})
        old = mcp.call("note_history", project_id="billing", path=keys["path"])
        assert [link["title"] for link in old["chain"]] == ["Payment keys", "Provider keys"]
        assert [r.get("status") for r in old["revisions"]] == ["superseded", "accepted", "proposed"]
        assert "vault_commit" not in old["revisions"][0] and old["revisions"][1]["vault_commit"]
        assert "-First idea" in old["revisions"][1]["diff"] and "+Second idea" in old["revisions"][1]["diff"]
        assert "Tr0ub4dor1x" not in json.dumps(old)
        # The dashboard can open the full text of a version, and only of this record.
        first = old["revisions"][2]["vault_commit"]
        text = api(server.url, "/projects/billing/version", path=keys["path"], commit=first)["markdown"]
        assert text.startswith("First idea") and "Tr0ub4dor1x" not in text
        for bad in ("HEAD", "0" * 40):
            try:
                api(server.url, "/projects/billing/version", path=keys["path"], commit=bad)
                raise AssertionError(f"opened {bad}")
            except HTTPError as error:
                assert error.code == 404, error.code
        assert old["commit"] and old["files"] == ["src/keys.txt"]
        assert mcp.call("note_history", project_id="billing", path=new["path"])["chain"] == old["chain"]
        used = api(server.url, "/projects/billing/history", path=plain["path"])
        assert [h["agent"] for h in used["handoffs"]] == ["Codex", "Claude"]
        assert used["chain"] == [] and len(used["revisions"]) == 1
        assert find(query="timeouts")[-1]["path"] == keys["path"], "closeness lifted a replaced decision"

    # A new session is told first about decisions on the files in progress.
    text = hook(machine, start, repo, "s1")["hookSpecificOutput"]["additionalContext"]
    assert text.index("Expiry policy") < text.index("Provider keys")
    assert "about `draft.txt`, which is in progress" in text or "about `expiry.txt`, which is in progress" in text


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        run(Path(directory))
    print("PASS: search follows the files in progress, records link to handoffs and files, decisions keep versions and successors.")
