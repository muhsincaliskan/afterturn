"""End-to-end protocol acceptance against a real Afterturn service and vault.

This uses independent MCP protocol sessions, not the Codex and Copilot models.
"""
from base64 import b64decode, b64encode
import json
from pathlib import Path
import tempfile
from urllib.error import HTTPError
from urllib.parse import urlencode
from zlib import crc32

from support import Instance, Mcp, api, cli, create_repo, eventually, git, request, request_bytes

FRAMEWORK = "northstar"
CONSUMER = "meridian"
LEGACY_DECISION = "decisions/initial-packaging.md"
FIXTURES = Path(__file__).parent / "fixtures"
DIAGRAM_NAME = "module-boundaries.png"
DIAGRAM_PATH = f"assets/{DIAGRAM_NAME}"
VECTOR_DIAGRAM = "module-boundaries.svg"
EDITABLE_DIAGRAM = "module-boundaries.drawio"
MEBIBYTE = 1024 * 1024


def fail(call, expected):
    try:
        call()
    except RuntimeError as exc:
        assert expected.lower() in str(exc).lower(), str(exc)
    else:
        raise AssertionError("Expected a tool refusal")


def fail_http(call, expected, message=None):
    try:
        call()
    except HTTPError as error:
        assert error.code == expected, error.code
        if message is not None:
            assert message in json.load(error)["error"].lower()
    else:
        raise AssertionError(f"Expected HTTP {expected}")


def attachment_url(url, project_id, **query):
    return f"{url}/api/projects/{project_id}/attachment?{urlencode(query)}"


def large_png():
    diagram = (FIXTURES / DIAGRAM_NAME).read_bytes()
    iend = diagram[-12:]
    assert iend[4:8] == b"IEND"
    text = b"Description\x00" + b"x" * (3 * MEBIBYTE)
    chunk = b"tEXt" + text
    length = len(text).to_bytes(4, "big")
    checksum = crc32(chunk).to_bytes(4, "big")
    return diagram[:-12] + length + chunk + checksum + iend


def verify_attachment_scope(url, reader, path, consumer_note_path):
    fail(lambda: reader.tool_result("attachment_read", project_id=CONSUMER, path=path), "not found")
    fail_http(lambda: request_bytes(attachment_url(url, CONSUMER, path=path)), 404)
    escape = f"../../{FRAMEWORK}/{path}"
    fail(lambda: reader.tool_result("attachment_read", project_id=CONSUMER, path=escape,
                                    note_path=consumer_note_path), "under assets/")
    escaped = attachment_url(url, CONSUMER, path=escape, note_path=consumer_note_path)
    fail_http(lambda: request_bytes(escaped), 400)


def verify_original_diagrams(url, writer, reader, note_path, consumer_note_path):
    for name, mime_type in [(VECTOR_DIAGRAM, "image/svg+xml"), (EDITABLE_DIAGRAM, "application/vnd.jgraph.mxfile")]:
        original = (FIXTURES / name).read_bytes()
        path = f"assets/{name}"
        data = b64encode(original).decode("ascii")
        saved = writer.call("attachment_save", project_id=FRAMEWORK, path=path, data=data)
        assert saved == {"path": path, "mime_type": mime_type, "size": len(original)}

        revised = b64encode(original + b"\n").decode("ascii")
        fail(lambda: writer.call("attachment_save", project_id=FRAMEWORK, path=path, data=revised), "already exists")

        link = f"../{path}"
        content = reader.tool_result("attachment_read", project_id=FRAMEWORK, path=link, note_path=note_path)
        [embedded] = content["content"]
        assert embedded["type"] == "resource"
        resource = embedded["resource"]
        assert resource["uri"] == f"afterturn://vault/{FRAMEWORK}/{path}"
        assert resource["mimeType"] == mime_type and resource["text"].encode("utf-8") == original

        status, headers, body = request_bytes(attachment_url(url, FRAMEWORK, path=link, note_path=note_path))
        assert status == 200 and headers.get_content_type() == mime_type and body == original
        assert headers["X-Content-Type-Options"] == "nosniff"
        assert headers["Cross-Origin-Resource-Policy"] == "same-origin"
        if name == VECTOR_DIAGRAM:
            assert headers.get_content_disposition() in (None, "inline")
            policy = {directive.strip() for directive in headers["Content-Security-Policy"].split(";")}
            assert {"sandbox", "default-src 'none'", "img-src data:", "style-src 'unsafe-inline'"} <= policy
        else:
            assert headers.get_content_disposition() == "attachment"
            assert headers.get_filename() == name
        verify_attachment_scope(url, reader, path, consumer_note_path)


def verify_decision_evidence(vault, url, writer, consumer_note_path):
    diagram = large_png()
    data = b64encode(diagram).decode("ascii")
    assert len(data) > 4 * MEBIBYTE
    saved = writer.call("attachment_save", project_id=FRAMEWORK, path=DIAGRAM_PATH, data=data)
    assert saved == {"path": DIAGRAM_PATH, "mime_type": "image/png", "size": len(diagram)}
    smaller = b64encode((FIXTURES / DIAGRAM_NAME).read_bytes()).decode("ascii")
    fail(lambda: writer.call("attachment_save", project_id=FRAMEWORK, path=DIAGRAM_PATH,
                             data=smaller), "already exists")

    rationale = "Keep vendor adapters outside the core so framework tests do not depend on a live provider."
    question = "Should the consumer or the adapter own the retry budget?"
    caption = "Dependency compass shows adapters pointing toward the framework core."
    image_link = f"../{DIAGRAM_PATH}"
    markdown = (
        f"{rationale}\n\n![{caption}]({image_link})\n\n"
        f"[Vector diagram](../assets/{VECTOR_DIAGRAM}) · [Editable drawing](../assets/{EDITABLE_DIAGRAM})\n\n"
        f"## Open question\n\n{question}"
    )
    metadata = {
        "status": "accepted",
        "source": "https://example.test/northstar/framework/blob/0123456789abcdef0123456789abcdef01234567/"
                  "docs/module-boundaries.md",
        "related_projects": [CONSUMER],
    }
    decision = writer.call("note_save", project_id=FRAMEWORK, kind="decision",
                           title="Separate framework modules", markdown=markdown, decision=metadata)
    note_path = decision["path"]
    stored_note = vault / "projects" / FRAMEWORK / note_path
    stored = stored_note.read_text()
    assert stored.startswith("---\ntitle: Separate framework modules\nstatus: accepted\n"), stored
    assert "related:\n- meridian\n" in stored and "afterturn_decision" not in stored

    reader = Mcp(url, "fresh-decision-reader")
    results = reader.call("note_search", project_id=FRAMEWORK, query="Dependency compass")["notes"]
    assert [result["path"] for result in results] == [note_path]
    assert reader.call("note_search", project_id=CONSUMER, query="Dependency compass")["notes"] == []
    readback = reader.call("note_read", project_id=FRAMEWORK, path=note_path)
    assert readback["decision"] == metadata
    assert rationale in readback["markdown"] and question in readback["markdown"]
    assert f"![{caption}]({image_link})" in readback["markdown"]
    assert api(url, f"/projects/{FRAMEWORK}/note", path=note_path) == readback

    image = reader.tool_result("attachment_read", project_id=FRAMEWORK, path=image_link, note_path=note_path)
    [content] = image["content"]
    assert content["type"] == "image" and content["mimeType"] == "image/png"
    assert b64decode(content["data"], validate=True) == diagram
    status, headers, body = request_bytes(attachment_url(url, FRAMEWORK, path=image_link, note_path=note_path))
    assert status == 200 and headers.get_content_type() == "image/png" and body == diagram

    missing_path = "assets/missing.png"
    fail(lambda: reader.tool_result("attachment_read", project_id=FRAMEWORK, path=missing_path), "not found")
    fail_http(lambda: request_bytes(attachment_url(url, FRAMEWORK, path=missing_path)), 404)
    verify_attachment_scope(url, reader, DIAGRAM_PATH, consumer_note_path)
    verify_original_diagrams(url, writer, reader, note_path, consumer_note_path)

    updated_markdown = f"{markdown}\n\nThe module dependency check now runs on every build."
    updated = writer.call("note_save", project_id=FRAMEWORK, kind="decision", title=decision["title"],
                          markdown=updated_markdown, path=note_path, revision=readback["revision"])
    assert updated["path"] == note_path and updated["revision"] != readback["revision"]
    assert updated["decision"] == metadata and "status: accepted\n" in stored_note.read_text()

    successor = writer.call("note_save", project_id=FRAMEWORK, kind="decision",
                            title="Make retry policy an adapter concern", markdown="Keep retry budgets with the adapters.",
                            decision={**metadata, "status": "proposed"})
    assert successor["decision"]["status"] == "proposed"
    successor = writer.call("note_save", project_id=FRAMEWORK, kind="decision", title=successor["title"],
                            markdown=successor["markdown"], path=successor["path"], revision=successor["revision"],
                            decision=metadata)
    superseded = {**metadata, "status": "superseded", "superseded_by": successor["path"]}
    writer.call("note_save", project_id=FRAMEWORK, kind="decision", title=decision["title"],
                markdown=updated_markdown, path=note_path, revision=updated["revision"], decision=superseded)
    earlier = reader.call("note_read", project_id=FRAMEWORK, path=note_path)
    assert earlier["decision"] == superseded
    next_decision = reader.call("note_read", project_id=FRAMEWORK, path=earlier["decision"]["superseded_by"])
    assert next_decision == successor

    legacy = eventually(lambda: reader.call("note_read", project_id=FRAMEWORK, path=LEGACY_DECISION))
    assert legacy["kind"] == "decision" and legacy.get("decision") is None
    assert "Keep packaging independent of the runtime." in legacy["markdown"]
    converted = (vault / "projects" / FRAMEWORK / LEGACY_DECISION).read_text()
    assert converted == "---\ntitle: Initial packaging\n---\n\nKeep packaging independent of the runtime.\n", converted
    return earlier


def post_note(url, project_id, payload):
    status, headers, body = request(
        f"{url}/api/projects/{project_id}/note", payload,
        {"Origin": url, "Content-Type": "application/json"},
    )
    assert status == 200 and headers.get_content_type() == "application/json"
    return json.loads(body)


def note_paths(entries):
    return {entry["path"] for entry in entries}


def verify_note_write_rejections(url, payload):
    endpoint = f"{url}/api/projects/{FRAMEWORK}/note"
    blocked = {**payload, "markdown": "BogusWriteMarker"}
    for headers, fields, status in [
        ({"Content-Type": "application/json"}, blocked, 403),
        ({"Content-Type": "application/json", "Origin": "null"}, blocked, 403),
        ({"Content-Type": "application/json", "Origin": "https://foreign.example"}, blocked, 403),
        ({"Content-Type": "application/json", "Origin": url, "Host": "foreign.example"}, blocked, 403),
        ({"Content-Type": "text/plain", "Origin": url}, blocked, 415),
        ({"Content-Type": "application/json", "Origin": url}, {**blocked, "project_id": CONSUMER}, 400),
    ]:
        fail_http(lambda: request(endpoint, fields, headers), status)
    assert api(url, f"/projects/{FRAMEWORK}/search", q="BogusWriteMarker")["notes"] == []


def verify_classification_views(url, reader, skill, reference, instruction):
    route = f"/projects/{FRAMEWORK}"
    project = api(url, route)
    skill_path, reference_path, instruction_path = skill["path"], reference["path"], instruction["path"]
    hidden_paths = {skill_path, reference_path, instruction_path}
    listed_paths = note_paths(project["notes"])
    assert not listed_paths & hidden_paths and LEGACY_DECISION in listed_paths
    assert hidden_paths <= note_paths(api(url, f"{route}/note-options")["notes"])
    assert reference_path in note_paths(reader.call("note_search", project_id=FRAMEWORK,
                                                   query="HttpSkillReference")["notes"])
    assert reader.call("note_read", project_id=FRAMEWORK, path=reference_path) == reference

    tools = reader.call("tool_list", project_id=FRAMEWORK)
    assert tools["tools"] == []
    assert project["local_skills"] == tools["local_skills"]
    assert note_paths(tools["local_skills"]) == {skill_path}
    assert tools["local_skills"][0]["classification"] == skill["classification"]
    instructions = reader.call("project_instructions", project_id=FRAMEWORK)["instructions"]
    assert project["instructions"] == instructions
    assert note_paths(instructions) == {instruction_path}
    assert instructions[0]["classification"] == instruction["classification"]
    assert reader.call("note_read", project_id=FRAMEWORK, path=instruction_path) == instruction

    consumer_tools = reader.call("tool_list", project_id=CONSUMER)
    assert consumer_tools["local_skills"] == []
    assert {tool["name"] for tool in consumer_tools["tools"]} == {"Trace a request"}
    assert reader.call("project_instructions", project_id=CONSUMER)["instructions"] == []


def verify_browser_writes(url, writer, foreign_note):
    route = f"/projects/{FRAMEWORK}"
    initial = {"kind": "note", "title": "Review framework boundaries", "markdown": "Draft review."}
    verify_note_write_rejections(url, initial)

    created = post_note(url, FRAMEWORK, initial)
    reference = post_note(url, FRAMEWORK, {"kind": "note", "title": "Review reference",
                                          "markdown": "HttpSkillReference checklist."})
    reader = Mcp(url, "browser-write-reader")
    assert created.get("classification") is None
    assert reader.call("note_read", project_id=FRAMEWORK, path=created["path"]) == created
    assert {created["path"], reference["path"]} <= note_paths(api(url, route)["notes"])

    update = {**initial, "path": created["path"], "revision": created["revision"],
              "markdown": "Check the core boundaries before reviewing integrations."}
    fail_http(lambda: post_note(url, CONSUMER, update), 404)
    fail_http(lambda: post_note(url, FRAMEWORK, {**update, "path": f"../personal/{foreign_note['path']}"}), 400)
    edited = post_note(url, FRAMEWORK, update)
    assert edited["path"] == created["path"] and edited["revision"] != created["revision"]
    assert edited["markdown"].strip() == update["markdown"] and edited.get("classification") is None

    classify = {**update, "revision": edited["revision"]}
    invalid_ref = {**classify, "classification": {"role": "skill", "references": [foreign_note["path"]]}}
    fail_http(lambda: post_note(url, FRAMEWORK, invalid_ref), 404)

    classification = {"role": "skill", "references": [reference["path"]]}
    skill = post_note(url, FRAMEWORK, {**classify, "classification": classification})
    assert skill["path"] == edited["path"] and skill["revision"] != edited["revision"]
    assert skill["classification"] == classification
    assert skill["markdown"].strip() == update["markdown"]
    assert reader.call("note_read", project_id=FRAMEWORK, path=skill["path"]) == skill
    instruction = post_note(url, FRAMEWORK, {
        "kind": "note", "title": "Framework review rule", "markdown": "Check that ports belong to the core.",
        "classification": {"role": "instruction", "scope": "Before reviewing framework changes"},
    })
    verify_classification_views(url, reader, skill, reference, instruction)

    stale = {**classify, "markdown": "Do not replace the newer review body."}
    fail_http(lambda: post_note(url, FRAMEWORK, stale), 409, "changed")
    assert api(url, f"{route}/note", path=skill["path"]) == skill

    legacy_edit = writer.call("note_save", project_id=FRAMEWORK, kind="note", title=skill["title"],
                              markdown="Review the core boundaries and record open questions.",
                              path=skill["path"], revision=skill["revision"])
    assert legacy_edit["classification"] == classification and legacy_edit["revision"] != skill["revision"]
    assert api(url, f"{route}/note", path=skill["path"]) == legacy_edit
    return legacy_edit


def run(base: Path):
    vault, repo = base / "vault", base / "checkout"
    create_repo(repo)
    cli("init", "--vault", vault)
    cli("project", "add", "--vault", vault, "meridian", "--name", "Meridian API", "--repo", repo)
    cli("project", "add", "--vault", vault, "sidetrack", "--name", "Sidetrack")
    cli("project", "add", "--vault", vault, FRAMEWORK, "--name", "Northstar Framework")
    legacy_file = vault / "projects" / FRAMEWORK / LEGACY_DECISION
    legacy_file.parent.mkdir()
    legacy_file.write_text("---\ntitle: Initial packaging\ntype: decision\n---\n\nKeep packaging independent of the runtime.\n")

    with Instance(vault) as server:
        url = server.url
        writer = Mcp(url, "independent-writer")
        tools = writer.rpc("tools/list")["tools"]
        assert {tool["name"] for tool in tools} == {
            "project_list", "note_search", "note_history", "note_read", "note_save", "handoff_save",
            "handoff_latest", "tool_register", "tool_list", "attachment_read", "attachment_save", "project_instructions",
            "artifact_save", "artifact_search", "artifact_read",
        }
        assert {p["id"] for p in writer.call("project_list")["projects"]} == {CONSUMER, "sidetrack", "personal", FRAMEWORK}
        empty = api(url, "/projects/sidetrack")
        assert empty["notes"] == [] and empty["latest"]["handoff"] is None and empty["tools"] == []
        decision = writer.call("note_save", project_id="meridian", kind="decision",
                               title="Use idempotency keys", markdown="Avoid duplicate charges on retries. MeridianReview.")
        sibling = writer.call("note_save", project_id="sidetrack", kind="decision",
                              title="Use idempotency keys", markdown="SidetrackOnly unrelated reasoning.")
        personal = writer.call("note_save", project_id="personal", kind="note",
                               title="Personal note", markdown="PersonalOnly entry.")
        assert decision["revision"] and decision["path"] != sibling["path"]
        fail(lambda: writer.call("note_read", project_id="sidetrack", path=decision["path"]), "not found")
        fail(lambda: writer.call("note_read", project_id="meridian", path="../sidetrack/" + sibling["path"]), "project-relative")
        fail(lambda: writer.call("note_save", project_id="sidetrack", kind="decision",
                                 title=decision["title"], markdown="not permitted",
                                 path=decision["path"], revision=decision["revision"]), "not found")

        early = writer.call("handoff_save", project_id="meridian", agent="Codex",
                            goal="Retry-safe billing", changes="Added key lookup.", next_step="Add a test.")
        latest = writer.call("handoff_save", project_id="meridian", agent="Codex",
                             goal="Retry-safe billing", changes="Added timeout test.",
                             verification={"command": "cargo test retry", "result": "5 tests passed"},
                             next_step="Review conflicts during a retry.")
        assert early["id"] != latest["id"]
        assert latest["observed_git"]["branch"] == "main"
        assert not latest["observed_git"]["dirty"]
        writer.call("tool_register", project_id="meridian", kind="skill",
                    name="Trace a request", source="https://example.com/tool", usage="Trace the retry path.")

        reader = Mcp(url, "fresh-independent-reader")
        assert reader.call("handoff_latest", project_id="meridian")["handoff"]["id"] == latest["id"]
        assert reader.call("handoff_latest", project_id="sidetrack")["handoff"] is None
        assert not reader.call("note_search", project_id="meridian", query="SidetrackOnly")["notes"]
        assert not reader.call("note_search", project_id="meridian", query="PersonalOnly")["notes"]
        assert reader.call("note_search", project_id="meridian", query="MeridianReview")["notes"][0]["path"] == decision["path"]
        assert reader.call("note_read", project_id="meridian", path=decision["path"])["markdown"] == decision["markdown"]
        view = api(url, "/projects/meridian")
        assert view["latest"]["handoff"]["id"] == latest["id"]
        assert view["notes"][0]["path"] == decision["path"]
        assert view["tools"][0]["name"] == "Trace a request"
        assert api(url, "/projects/meridian/note", path=decision["path"])["revision"] == decision["revision"]

        decision = writer.call("note_save", project_id="meridian", kind="decision",
                               title=decision["title"], markdown="Accepted change from the agent.",
                               path=decision["path"], revision=decision["revision"])
        path = vault / "projects" / "meridian" / decision["path"]
        path.write_text(path.read_text() + "\nExternalEditMarker\n")
        current = eventually(lambda: (
            note if "ExternalEditMarker" in (note := reader.call("note_read", project_id="meridian", path=decision["path"]))["markdown"] else None
        ))
        assert current["revision"] != decision["revision"]
        assert "ExternalEditMarker" in api(url, "/projects/meridian/note", path=decision["path"])["markdown"]
        fail(lambda: writer.call("note_save", project_id="meridian", kind="decision",
                                 title=decision["title"], markdown="Do not overwrite",
                                 path=decision["path"], revision=decision["revision"]), "changed")
        git(repo, "checkout", "-b", "follow-up")
        assert api(url, "/projects/meridian")["latest"]["ref_state"] == "moved_ref"
        fail_http(lambda: request(url + "/mcp", headers={"Origin": "https://foreign.example", "Accept": "text/event-stream"}), 403)
        earlier = verify_decision_evidence(vault, url, writer, decision["path"])
        browser_skill = verify_browser_writes(url, writer, personal)

    # A Basic Memory project from before Afterturn: previewed, then imported, never changed.
    old = base / "basic-memory"
    (old / "work/img").mkdir(parents=True)
    (old / "work/img/flow.png").write_bytes(b"\x89PNG")
    original = "---\ntitle: Queue retries\ntype: decision\npermalink: work/queue-retries\n---\n\nImportedMarker ![flow](img/flow.png)\n"
    (old / "work/queue-retries.md").write_text(original)
    preview = cli("import", "basic-memory", old, "--project", "sidetrack", "--vault", vault)
    assert "decisions/queue-retries.md" in preview and "Nothing was written" in preview
    assert not (vault / "projects/sidetrack/decisions/queue-retries.md").exists()
    cli("import", "basic-memory", old, "--project", "sidetrack", "--vault", vault, "--apply")
    assert (old / "work/queue-retries.md").read_text() == original
    assert "1 notes would be converted" not in cli("migrate", "--vault", vault)

    with Instance(vault) as restarted:
        imported = Mcp(restarted.url, "importer").call("note_search", project_id="sidetrack", query="ImportedMarker")["notes"]
        assert [n["path"] for n in imported] == ["decisions/queue-retries.md"]
        body = api(restarted.url, "/projects/sidetrack/note", path="decisions/queue-retries.md")["markdown"]
        assert "![flow](../assets/work/img/flow.png)" in body
        view = api(restarted.url, "/projects/meridian")
        assert view["latest"]["handoff"]["id"] == latest["id"]
        assert view["latest"]["ref_state"] == "moved_ref"
        assert view["tools"][0]["name"] == "Trace a request"
        assert "ExternalEditMarker" in api(restarted.url, "/projects/meridian/note", path=decision["path"])["markdown"]
        assert api(restarted.url, f"/projects/{FRAMEWORK}/note", path=earlier["path"]) == earlier
        assert api(restarted.url, f"/projects/{FRAMEWORK}/note", path=browser_skill["path"]) == browser_skill

    print("PASS: native memory store, legacy note conversion, Basic Memory import, browser note writes and classification, independent MCP sessions, decision evidence and history, isolation, editor sync, stale write, Git drift, and restart.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="afterturn-smoke-") as path:
        run(Path(path))
