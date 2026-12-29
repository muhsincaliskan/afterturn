import { useEffect, useRef, useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import { Icon } from './icons'
import { decisionStatusLabel, noteUrl, projectUrl, recordType, recordTypeLabel, useResource } from './data'
import type { Near, NoteLink, ProjectToday, RecordType } from './data'

const dateTime = new Intl.DateTimeFormat('en-GB', { dateStyle: 'medium', timeStyle: 'short' })
const dateOnly = new Intl.DateTimeFormat('en-GB', { dateStyle: 'medium' })
const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' })
const steps: [Intl.RelativeTimeFormatUnit, number][] = [['minute', 60], ['hour', 24], ['day', 7]]

function sinceNow(date: Date) {
  let value = (date.valueOf() - Date.now()) / 60_000
  if (Math.abs(value) < 1) return 'just now'
  for (const [unit, size] of steps) {
    if (Math.abs(value) < size) return relative.format(Math.trunc(value), unit)
    value /= size
  }
  return dateOnly.format(date)
}

/** The same words as `When`, for labels that cannot hold an element. */
export function whenText(value?: string) {
  const date = new Date(value ?? '')
  return Number.isNaN(date.valueOf()) ? 'at an unknown time' : sinceNow(date)
}

// "2 hours ago" for the last week, then the date. The full time is the title.
export function When({ value }: { value: string }) {
  // A date without a time is a calendar day, not midnight in UTC.
  const day = /^\d{4}-\d{2}-\d{2}$/.test(value)
  const date = new Date(day ? `${value}T00:00` : value)
  if (Number.isNaN(date.valueOf())) return <>{value}</>
  return <time dateTime={value} title={day ? undefined : dateTime.format(date)}>{day ? dateOnly.format(date) : sinceNow(date)}</time>
}

export function Loading({ text = 'Loading project…' }: { text?: string }) {
  return <p className="loading" role="status"><span className="spinner" aria-hidden="true" />{text}</p>
}

export function Problem({ message, retry }: { message: string; retry: () => void }) {
  return <section className="notice" role="alert"><Icon name="alert" /><div><h2>Couldn’t load this view</h2><p>{message}</p><button className="button" type="button" onClick={retry}><Icon name="refresh" /> Try again</button></div></section>
}

export function PageTitle({ children, long }: { children: ReactNode; long?: boolean }) {
  const ref = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    ref.current?.focus({ preventScroll: true })
  }, [])
  return <h1 ref={ref} tabIndex={-1} data-long={long || undefined}>{children}</h1>
}

// Agents and Git change records while the page is open in the background.
export function useRefreshOnReturn(refresh: () => void) {
  const latest = useRef(refresh)
  useEffect(() => { latest.current = refresh })
  useEffect(() => {
    const update = () => { if (document.visibilityState === 'visible') latest.current() }
    document.addEventListener('visibilitychange', update)
    return () => document.removeEventListener('visibilitychange', update)
  }, [])
}

// The query lives in the URL, so Back returns to the results.
export function useSearch() {
  const [query, setQuery] = useSearchParams()
  const search = query.get('q')?.trim() ?? ''
  return { search, setSearch: (value: string) => setQuery(value ? { q: value } : {}, { preventScrollReset: true }) }
}

export function SearchForm({ label, placeholder, search, onSearch }: { label: string; placeholder: string; search: string; onSearch: (value: string) => void }) {
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    onSearch(String(new FormData(event.currentTarget).get('query') ?? '').trim())
  }
  return <form className="search" role="search" aria-label={label} onSubmit={submit}>
    <label className="sr-only" htmlFor="note-query">{placeholder}</label>
    <input id="note-query" name="query" type="search" placeholder={placeholder} defaultValue={search} key={`${label}:${search}`} maxLength={500} enterKeyHint="search" autoComplete="off" />
    <button className="search-go" type="submit" aria-label="Search"><Icon name="search" /></button>
  </form>
}

export type ListedRecord = NoteLink & { project_id: string; project?: string; excerpt?: string; near?: Near }

const nearText: Record<Near['reason'], string> = {
  names_file: 'About', names_folder: 'About the folder of', changed_in_handoff: 'Used while changing',
}

// An excerpt is cut from Markdown source; show its words, not its markup.
function plainText(markdown: string) {
  return markdown
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    // The cut can fall inside a link.
    .replace(/\]\([^)]*\)?/g, '')
    .replace(/(^|\s)(?:#{1,6}|[-*>])(?=\s)/g, '$1')
    .replace(/\*\*|__|`/g, '')
    .replace(/\s+/g, ' ')
    .trim()
}

// `typed` lists hold one kind of record, so the rows do not repeat it.
export function RecordList({ items, empty, typed = false }: { items: ListedRecord[]; empty: string; typed?: boolean }) {
  if (!items.length) return <p className="empty-text">{empty}</p>
  return <ul className="record-list">
    {items.map(note => <li key={`${note.project_id}/${note.path}`} data-status={note.status}><Link to={noteUrl(note.project_id, note.path)}>
      <strong>{note.title}</strong>
      <span className="record-kind">{!typed && <span>{recordTypeLabel[recordType(note)]}</span>}
        {note.status && <span className="record-status">{decisionStatusLabel[note.status]}</span>}
        {note.classification?.scope && <span>{note.classification.scope}</span>}
        {note.shared && <span>Given to agents</span>}
        {note.project && <span>{note.project}</span>}
      </span>
      {note.excerpt && <span className="record-excerpt">{plainText(note.excerpt)}</span>}
      {note.near && <span className="record-near">{nearText[note.near.reason]} <code>{note.near.file}</code>, which has changed lately</span>}
      {note.updated && <span className="record-when"><When value={note.updated} /></span>}
    </Link></li>)}
  </ul>
}

const typeOrder: RecordType[] = ['decision', 'note', 'skill', 'instruction']
const typePlural: Record<RecordType, string> = { decision: 'Decisions', note: 'Notes', skill: 'Skills', instruction: 'Instructions' }

export function SearchResults({ url, search, onClear, place, project, projects = [], onFound, children }: {
  url: string; search: string; onClear: () => void
  /** The one project searched, if not all of them. */
  place?: string
  project: (note: NoteLink & { project_id: string }) => string | undefined
  /** Projects whose name matches. */
  projects?: ProjectToday[]
  onFound?: (projects: string[]) => void
  children?: ReactNode
}) {
  const matches = useResource<{ notes: ListedRecord[] }>(`${url}?${new URLSearchParams({ q: search })}`)
  const [only, setOnly] = useState<RecordType>()
  const notes = matches.status === 'ready' ? matches.data.notes : undefined
  const found = notes && [...new Set(notes.map(note => note.project_id))].join('\n')
  const report = useRef(onFound)
  useEffect(() => { report.current = onFound })
  useEffect(() => { if (found !== undefined) report.current?.(found ? found.split('\n') : []) }, [found])
  const types = typeOrder.filter(type => notes?.some(note => recordType(note) === type))
  const active = only && types.includes(only) ? only : undefined
  const listed = notes?.filter(note => !active || recordType(note) === active) ?? []
  return <section className="results" aria-labelledby="results-heading">
    <div className="section-head">
      <h1 id="results-heading">Results for <q>{search}</q>{place && ` in ${place}`}</h1>
      <button className="text-button" type="button" onClick={onClear}>Clear search</button>
    </div>
    {types.length > 1 && <div className="filters" role="group" aria-label="Kind of record">
      <button type="button" aria-pressed={!active} onClick={() => setOnly(undefined)}>Everything</button>
      {types.map(type => <button key={type} type="button" aria-pressed={active === type} onClick={() => setOnly(type)}>{typePlural[type]}</button>)}
    </div>}
    {projects.length > 0 && !active && <ul className="rows" aria-label="Projects">{projects.slice(0, 8).map(({ project: { id, name }, last_saved }) =>
      <li key={id}><Link to={projectUrl(id)}><strong>{name}</strong><span>Project{last_saved && <>, saved <When value={last_saved} /></>}</span></Link></li>)}</ul>}
    {matches.status === 'loading' ? <Loading text="Searching notes…" /> :
      matches.status === 'error' ? <Problem message={matches.error} retry={matches.retry} /> :
      (listed.length > 0 || !projects.length) && <RecordList items={listed.map(note => ({ ...note, project: project(note) }))} empty="No notes matched. Try another term." typed={Boolean(active)} />}
    {children}
  </section>
}
