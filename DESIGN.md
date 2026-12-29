# Dashboard design

The dashboard is the developer's view of a shared memory. It answers three questions: what is next, what needs me, and where is the thing I remember? **Today** opens on the next step of the last handoff, in the largest type on the page, with the buttons that continue it in another agent. What needs the developer follows, then the other projects.

## The plate

The plate is one continuous line, and each project is a fold in it. It has to work for three projects and for several hundred, so the drawing scales and nothing depends on names fitting.

- **Order:** the project saved to last comes first. The line runs back and forth from there, with ages at the left when there are many projects.
- **Density:** more parallel lines mean more recent work.
- **Depth:** a deeper fold holds more records.
- **Red:** the project needs the developer, because Git has commits that no handoff describes or because findings wait to be sorted. During a search, red marks the projects with a match.
- **Ink:** the fold being shown.

Names appear above the folds, for every project up to twelve and only for red ones beyond that. Pointing at a fold names it, and on a phone the first tap names it and the second opens it. The keyboard moves along it as a slider. Opening a fold straightens it into the line on the project page, where each mark is a record, a tall mark is a handoff, and a broken red end is work after the last handoff. Do not draw anything that does not stand for data.

## Everything around it

The ground is a cool grey, the type is Archivo, slightly condensed in headings, and lists are separated by hairlines. Red is spent only on what needs attention. Links and main actions use ink. Leave out glass, gradients, shadows, decorative icons and rows of identical cards. The one card is a finding, because it is picked up, moved and put away.

Findings are sorted one at a time, by swiping or with **Discard** and **Keep**, and a discard can be undone. A record with several versions gets a slider; the text follows it, and the changed words are marked. "How it got here" sits beside the record when there is room. Leave a section out when there is nothing to show. In search, say why a result moved up, next to that result.

A project page keeps the agent's reported result apart from what Git shows. Files appear as previews with their latest version, and say when they changed after they were described. HTML previews run in a sandbox, and small previews run no scripts.

**Setup** is a numbered list, because its steps are done in order: the private repository and sync, the agents, a project, another computer, a check. It opens by itself while there are no projects, and stays in the header as the place to sync by hand.

## Rules that hold on every page

Notes, files and searches open at their own URL. Keep real links, browser history, visible focus, and simple retry states. On a phone the search stays at the bottom, within reach of a thumb. Show no control for something the product cannot do yet.

Give diagrams, tables and the Markdown editor more room than paragraphs, whose line length should remain comfortable. Use the same Markdown rendering for preview and readback. Show revision conflicts beside the draft so a user can compare the saved version before changing anything. List a vault skill once in Tools, with links to its supporting notes. Label an instruction with the repository or directory where the developer intends it to apply.

Use Chrome's [Modern Web Guidance](https://developer.chrome.com/docs/modern-web-guidance/guides), especially semantic HTML, responsive layout, typography, dark mode and accessible focus. Apply [Vercel React Best Practices](https://vercel.com/blog/introducing-react-best-practices) where they fit a React SPA. The Markdown renderer loads only on note views.
