import { useEffect, useRef, useState } from 'react'
import type { PointerEvent } from 'react'
import { Link } from 'react-router-dom'
import { Icon } from './icons'
import { PageTitle, When } from './ui'
import { noteUrl, reviewSuggestion } from './data'
import type { Suggestion } from './data'

type Decided = { item: Suggestion; action: 'keep' | 'discard'; path?: string }
const far = 90
const keyOf = (item: Suggestion) => `${item.project_id}/${item.id}`

// What agents found out and want remembered, one at a time. Nothing here
// reaches another session until it is kept.
export function FindingsPage({ items, names, onChange }: { items: Suggestion[]; names: Map<string, string>; onChange: () => void }) {
  // The list keeps its order while this page is open, so Undo has a place to return to.
  const [all] = useState(items)
  const [decided, setDecided] = useState<Decided[]>([])
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const card = useRef<HTMLElement>(null)
  const heading = useRef<HTMLDivElement>(null)
  const drag = useRef<number | undefined>(undefined)
  const moved = useRef(false)
  const waiting = all.filter(item => !decided.some(entry => keyOf(entry.item) === keyOf(item)))
  const current = waiting.at(0)
  const project = (item: Suggestion) => names.get(item.project_id) ?? item.project_id
  const currentKey = current && keyOf(current)
  useEffect(() => {
    if (moved.current) (card.current ?? heading.current?.querySelector('h1'))?.focus({ preventScroll: true })
  }, [currentKey])

  function settle(offset: number) {
    if (card.current) card.current.style.transform = offset ? `translateX(${offset}px) rotate(${offset / 40}deg)` : ''
  }
  async function decide(action: 'keep' | 'discard') {
    if (!current || busy) return
    setBusy(true)
    const answer = await reviewSuggestion(current, action)
    setBusy(false)
    setError(answer.error ?? '')
    settle(0)
    if (answer.error) return
    moved.current = true
    setDecided(old => [{ item: current, action, path: answer.path }, ...old])
    onChange()
  }
  async function undo(entry: Decided) {
    setBusy(true)
    const answer = await reviewSuggestion(entry.item, 'restore')
    setBusy(false)
    setError(answer.error ?? '')
    if (answer.error) return
    moved.current = true
    setDecided(old => old.filter(other => other !== entry))
    onChange()
  }
  // A finger drags the card; a mouse can still select its text.
  function down(event: PointerEvent<HTMLElement>) {
    if (event.pointerType === 'mouse' || busy) return
    drag.current = event.clientX
    event.currentTarget.setPointerCapture(event.pointerId)
  }
  function up(event: PointerEvent<HTMLElement>) {
    if (drag.current === undefined) return
    const offset = event.clientX - drag.current
    drag.current = undefined
    if (Math.abs(offset) > far) void decide(offset > 0 ? 'keep' : 'discard')
    else settle(0)
  }
  return <div className="page findings">
    <nav aria-label="Breadcrumb"><Link className="back-link" to="/"><Icon name="left" />Back to Today</Link></nav>
    <div ref={heading}><PageTitle>{current ? `${waiting.length === 1 ? '1 finding' : `${waiting.length} findings`} to sort` : 'All sorted'}</PageTitle></div>
    <p className="muted">{current ? 'Will a later session need this? Agents see only what you keep.' : 'New findings show up after a handoff.'}</p>
    {current && <>
      <div className="pile" data-more={waiting.length > 1 || undefined}>
        <article key={currentKey} ref={card} tabIndex={-1} className="finding" aria-labelledby="finding-title" onPointerDown={down}
          onPointerMove={event => { if (drag.current !== undefined) settle(event.clientX - drag.current) }} onPointerUp={up}
          onPointerCancel={() => { drag.current = undefined; settle(0) }}>
          <h2 id="finding-title">{current.title}</h2>
          <p className="finding-text">{current.text}</p>
          <p className="finding-source">Claimed by {current.agent} in {project(current)}, <When value={current.learned_at} />{current.commit && <>, at <code>{current.commit.slice(0, 7)}</code></>}. Afterturn did not check it.</p>
        </article>
      </div>
      <div className="finding-actions">
        <button className="action-secondary" type="button" aria-disabled={busy} onClick={() => void decide('discard')}>Discard</button>
        <button className="action-primary" type="button" aria-disabled={busy} onClick={() => void decide('keep')}>Keep</button>
      </div>
    </>}
    {error && <p className="finding-error" role="alert">{error}</p>}
    {decided.length > 0 && <ul className="decided" aria-label="Decided just now">{decided.map(entry => <li key={keyOf(entry.item)}>
      <strong>{entry.action === 'keep' ? 'Kept' : 'Discarded'}</strong><span>{entry.item.title}</span>
      {entry.action === 'discard' ? <button className="text-button" type="button" disabled={busy} aria-label={`Undo: ${entry.item.title}`} onClick={() => void undo(entry)}>Undo</button>
        : entry.path && <Link to={noteUrl(entry.item.project_id, entry.path)}>Open the note</Link>}
    </li>)}</ul>}
  </div>
}
