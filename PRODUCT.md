# Product

Afterturn is a second brain and memory layer for a developer and the coding agents they use. Its job is a smooth switch between agents: when Claude stops and Codex continues, on this computer or another, little of the output and context should be lost.

When needed, it should also act as the developer's own second brain, apart from any agent or repository: a place to put a thought, a preference or a finding once, and to get it back with its source instead of working it out again. Personal notes and the search across every project serve this today. Capturing something away from the dashboard and an agent session is not covered yet.

Work belongs to a project and can span several repositories. A new session should be able to answer “Why did we choose this?”, show where the answer came from, explain whether it still applies, and pick up the next open question.

## Who it is for

Any developer who moves between coding agents or computers and has to explain the same work again. Its author is the first user, but the problem is not specific to one person, so defaults, wording and setup should make sense to someone who did not build it.

So far this is a judgement, not a finding: nobody else is known to have tried it. One thing stands in the way today: outside macOS, installing means building from source with Rust and Node.

## What a handoff is for

A handoff is a part of the product, not the product. It carries one session's work to the next, and it is where lasting memory comes from.

| Stage | What it holds | How it reaches an agent |
| --- | --- | --- |
| Handoff | Where work stopped: goal, changes, reported verification, next step, and the Git state Afterturn observed. | The latest one, at every session start in that project. |
| Suggestion | Up to three findings an agent attached to a handoff. | Not at all, until the developer keeps it. |
| Kept note, decision | Knowledge the project relies on, with its source. | Current titles at session start, text through search and `note_read`. |
| Personal note | What the developer wants true in every project. | Its text at session start, only if the developer turned that on. Agents can also open Personal directly. |

## Principles

- **Separate claims from evidence.** A summary, a test result or a finding is what an agent said. Git state is what Afterturn saw. Show which is which.
- **The developer decides what lasts.** Handoffs are not summarized into memory automatically, because one wrong claim would then be repeated to every later session.
- **Personal stays private by default.** Each note is given to agents by an explicit switch that no MCP tool can change.
- **Files are the source of truth.** Everything is Markdown in the developer's own Git repository, readable without Afterturn.
- **Never hold up the agent.** A failing hook reports the problem and lets the session go on.
- **Say what was not checked.** That applies to `afterturn doctor`, to handoffs and to these documents.

## Where knowledge lives

| When writing something down | Where it belongs |
| --- | --- |
| An investigation, candidate design, open question, or handoff that a later session will need | The owning project's Afterturn memory. Record enough context to resume the work. |
| An accepted contract, maintained architecture diagram, or operating instruction that ships with the code | The responsible repository. Link to its path and relevant revision from Afterturn, with a short explanation of the decision. |
| An HTML demo, picture, or other file in the repository that later sessions will need | Its place in the repository, with an Afterturn card that names its decision and latest version. A copy in Afterturn when the developer asks for one. |
| A sketch, screenshot, or diagram needed to understand a memory note, with no maintained copy elsewhere | An attachment in the owning project's vault, linked from the note with a caption. |
| A finding that affects several projects | One owning project, with explicit links to the others. A service can use a framework while owning its own deployment decisions. |
| A preference the developer wants applied across projects | Personal memory, given to agents with its switch. Keep a team-specific convention with its project. |
| A skill document kept in the vault, or instructions for a specific directory | Classify the existing Markdown record in place. A skill links to its supporting documents. An instruction records where it applies. |
| An external skill, MCP server, or plugin | A tool reference with its purpose and source. Its implementation and release instructions live in its repository. |

A working note can lead to a team decision. When that happens, retain the reasoning and point readers to the adopted document. When the decision changes, link the older record to its successor so a later agent can explain both the current behavior and its history.

## Experience

A developer can write Markdown directly in the local dashboard, edit it externally, or ask an agent to update it. All three work with the same paths. When a different agent resumes work, it should be able to identify the decision that applies, the evidence behind it, the instructions for the active repository, and the skill and references needed for the next step. A handoff records where work stopped and distinguishes reported verification from observed Git state.

## Design references

- Obsidian's local graph centers on the open note. A later Afterturn view can focus on one decision and label what each neighboring record means, such as its replacement or its evidence. [Obsidian local graph](https://obsidian.md/help/plugins/graph)
- Avenox documents how a shared vault reaches different agents and which client flows have actually been verified. Use independent client readback to test Afterturn's handoffs. [Avenox Beyin](https://github.com/avenoxai/avenoxbeyin)
- Backstage catalogs ownership alongside software metadata. Afterturn can use the same distinction between who owns a decision and which services use it. [Backstage Software Catalog](https://backstage.io/docs/features/software-catalog/)

The [roadmap](AFTERTURN.md) lists what works, what is not verified and what comes next.
