"""Start a read-only dashboard demo seeded through the real MCP server."""
from __future__ import annotations

import argparse
from pathlib import Path
import shutil
import signal
import tempfile
from textwrap import dedent
import threading

from support import Instance, Mcp, cli, create_repo, git


FIXTURES = Path(__file__).parent / "fixtures"
DIAGRAM_NAME = "module-boundaries"


def seed_diagrams(assets: Path):
    assets.mkdir()
    for stem, suffixes in (
        (DIAGRAM_NAME, (".svg", ".drawio", ".png")),
        ("rollout", (".drawio", ".png")),
        ("draft", (".drawio",)),
    ):
        for suffix in suffixes:
            shutil.copyfile(FIXTURES / (DIAGRAM_NAME + suffix), assets / (stem + suffix))


def seed_architecture(mcp: Mcp):
    checklist = mcp.call("note_save", project_id="northstar", kind="note",
                         title="Boundary rollout checklist",
                         markdown=dedent("""\
                             Compare tracing across the API, core payment rules, and the provider adapter.

                             ![Rollout diagram](../assets/rollout.drawio)

                             ![Draft diagram](../assets/draft.drawio)
                             """))
    decision = mcp.call(
        "note_save", project_id="northstar", kind="decision",
        title="Choose module boundaries for payment services",
        decision={"status": "accepted",
                  "source": "https://example.com/northstar/framework/blob/a8e4f90/docs/modules.md",
                  "related_projects": ["meridian"]},
        markdown=dedent(f"""\
            ## Rationale

            Keep payment rules independent of HTTP and provider SDKs. Meridian calls the core use cases. Provider adapters implement ports owned by the core so changing a provider does not change business rules.

            ## Architecture diagram

            ![Meridian API and provider adapters depend on the payment core](../assets/{DIAGRAM_NAME}.svg)

            The arrows show dependencies on the payment core. [Open the diagram](../assets/{DIAGRAM_NAME}.svg) or review the [rollout checklist](../{checklist['path']}).

            [Download editable diagram](../assets/{DIAGRAM_NAME}.drawio)

            ## Open question

            Should the first provider adapter own retry timing or should the runtime own it?
            """),
    )
    mcp.call("note_save", project_id="northstar", kind="decision",
             title="Keep provider calls in the payment core",
             decision={"status": "superseded", "superseded_by": decision["path"]},
             markdown="The original layout kept provider calls in core. It made changes to the provider SDK hard to isolate.")


DEMO_PAGE = """<!doctype html><html lang="en"><meta charset="utf-8"><title>Retry</title>
<style>body{{margin:0;font:22px sans-serif;background:#f6f4ee;color:#16302b}}header{{background:#16302b;color:#fff;padding:24px 48px}}
main{{padding:64px 48px}}button{{font:inherit;padding:16px 28px;background:#c2541f;color:#fff;border:0}}</style>
<header>Checkout</header><main><h1>{state}</h1><p>Your card was not charged twice.</p><button>Try again</button></main></html>
"""
DEMO_DRAWING = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 500"><rect width="800" height="500" fill="#f7f9fd"/>
<g fill="#dbe3f8" stroke="#223" stroke-width="3"><rect x="60" y="200" width="180" height="90"/><rect x="310" y="200" width="180" height="90"/><rect x="560" y="200" width="180" height="90"/></g>
<path d="M240 245H310M490 245H560" stroke="#223" stroke-width="3"/>
<g font-family="sans-serif" font-size="26" text-anchor="middle"><text x="150" y="254">Client</text><text x="400" y="254">Key store</text><text x="650" y="254">Provider</text></g></svg>
"""


def sync_vault(vault: Path):
    git(vault, "add", "projects")
    git(vault, "-c", "user.name=Afterturn Fixture", "-c", "user.email=fixture@example.test", "commit", "-m", "Sync")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8871)
    args = parser.parse_args()
    stopped = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: stopped.set())
    signal.signal(signal.SIGINT, lambda *_: stopped.set())
    with tempfile.TemporaryDirectory(prefix="afterturn-demo-") as path:
        root = Path(path)
        vault, repo = root / "vault", root / "meridian"
        create_repo(repo)
        git(repo, "checkout", "-b", "feat/retry-keys")
        cli("init", "--vault", vault)
        cli("project", "add", "--vault", vault, "meridian", "--name", "Meridian API", "--repo", repo)
        cli("project", "add", "--vault", vault, "sidetrack", "--name", "Sidetrack CLI")
        framework = root / "northstar"
        create_repo(framework)
        cli("project", "add", "--vault", vault, "northstar", "--name", "Northstar Framework", "--repo", framework)
        seed_diagrams(vault / "projects" / "northstar" / "assets")
        git(vault, "init", "-b", "main")
        with Instance(vault, args.port) as instance:
            mcp = Mcp(instance.url, "synthetic-dashboard-fixture")
            seed_architecture(mcp)
            mcp.call("handoff_save", project_id="northstar", agent="Copilot",
                     goal="Separate provider adapters from the payment core.",
                     changes="Moved the first adapter behind a port owned by the core.",
                     next_step="Decide whether the adapter or the runtime owns retry timing.")
            # Work that no handoff describes yet.
            (framework / "adapter.md").write_text("Second adapter\n")
            git(framework, "add", "adapter.md")
            git(framework, "-c", "user.name=Afterturn Fixture", "-c", "user.email=fixture@example.test",
                "commit", "-m", "Add the second adapter")
            forever = mcp.call("note_save", project_id="meridian", kind="decision",
                               title="Retry until the provider answers", decision={"status": "accepted"},
                               markdown="A payment must not be lost, so the client keeps trying.")
            mcp.call("note_save", project_id="meridian", kind="decision", title="Refund by hand",
                     markdown="Support approves each refund.")
            sync_vault(vault)
            (repo / "src").mkdir()
            (repo / "src/retry.rs").write_text("// Synthetic retry policy\n")
            keys = mcp.call("note_save", project_id="meridian", kind="decision", files=["src/retry.rs"],
                            title="Use idempotency keys for retries", decision={"status": "proposed"},
                            markdown="Keep retrying the same request.\n\n## Why\n\nA network timeout does not tell us whether the operation succeeded.")
            mcp.call("note_save", project_id="meridian", kind="decision", path=forever["path"], revision=forever["revision"],
                     title=forever["title"], markdown=forever["markdown"],
                     decision={"status": "superseded", "superseded_by": keys["path"]})
            sync_vault(vault)
            mcp.call("note_save", project_id="meridian", kind="decision", path=keys["path"], revision=keys["revision"],
                     title="Use idempotency keys for retries", decision={"status": "accepted"},
                     markdown="Keep retrying the same request safe by retaining the result for a stable operation key.\n\n## Why\n\nA network timeout does not tell us whether the operation succeeded.")
            mcp.call("note_save", project_id="meridian", kind="note",
                     title="Release checklist",
                     markdown="Verify conflict responses and review the rollout notes before merging.")
            (repo / "demos").mkdir()
            (repo / "demos/retry-1.html").write_text(DEMO_PAGE.format(state="Payment failed"))
            (repo / "demos/retry-2.html").write_text(DEMO_PAGE.format(state="Checking the first attempt"))
            (repo / "demos/retry-flow.svg").write_text(DEMO_DRAWING)
            first = mcp.call("artifact_save", project_id="meridian", title="Retry screen 1", file="demos/retry-1.html",
                             description="What the customer sees when a payment times out.", records=[keys["path"]])
            mcp.call("artifact_save", project_id="meridian", title="Retry screen 2", file="demos/retry-2.html",
                     description="Tells the customer that the first attempt is still being checked.",
                     records=[keys["path"]], replaces=first["path"])
            mcp.call("artifact_save", project_id="meridian", title="Retry flow", file="demos/retry-flow.svg",
                     description="Where the key is stored and looked up.", records=[keys["path"]])
            for agent, goal, next_step in (
                ("Claude", "Find why some payments are charged twice.", "Reproduce the timeout with a slow provider."),
                ("Claude", "Reproduce the double charge.", "Choose how to recognise a repeated request."),
            ):
                mcp.call("handoff_save", project_id="meridian", agent=agent, goal=goal,
                         changes="Notes only, no code changed.", next_step=next_step)
            mcp.call("handoff_save", project_id="meridian", agent="Codex",
                     goal="Make payment retries safe to repeat.",
                     changes="Added an idempotency key and covered the timeout path.", records=[keys["path"]],
                     verification={"command": "cargo test retry", "result": "5 passed in this synthetic example"},
                     learned=[
                         {"title": "The provider repeats a timed-out request on its own",
                          "text": "It sends the same payment again after 30 seconds, even when our client does not retry. Any change to timeouts has to allow for a second call."},
                         {"title": "The sandbox accepts a reused key with a different amount",
                          "text": "Production rejects it. A passing sandbox run does not cover the conflict path."},
                     ],
                     next_step="Review the conflict path when a key is reused with a different request.")
            mcp.call("tool_register", project_id="meridian", kind="skill", name="Trace a request",
                     source="https://example.com/afterturn/example-skill",
                     usage="Follow a payment across retry, timeout, and conflict paths.")
            mcp.call("tool_register", project_id="meridian", kind="mcp", name="Payments sandbox",
                     source="https://example.com/afterturn/payments-sandbox",
                     usage="Replay a payment against a local sandbox before changing retry rules.")
            print(f"Dashboard fixture ready · {instance.url}", flush=True)
            print(f"Synthetic Git checkout · {repo}", flush=True)
            stopped.wait()


if __name__ == "__main__":
    main()
