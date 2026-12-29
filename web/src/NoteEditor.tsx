import { Suspense, lazy, useDeferredValue, useEffect, useId, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { noteApi, noteOptionsUrl, recordType, recordTypeLabel, saveNote, useResource } from './data'
import type { Note, NoteLink, RecordType } from './data'
import { clearDraft, draftKey, keepDraft, noteInput, recordTypes, restoreDraft, sameDraft, startDraft } from './noteDraft'
import type { NoteDraft } from './noteDraft'

const Markdown = lazy(() => import('./Markdown'))
const previewPaths: Record<RecordType, string> = {
  note: 'notes/draft.md',
  decision: 'decisions/draft.md',
  skill: 'notes/draft.md',
  instruction: 'notes/draft.md',
}

function SupportingNotes({ projectId, notePath, references, change }: {
  projectId: string; notePath?: string; references: string[]; change: (refs: string[]) => void
}) {
  const state = useResource<{ notes: NoteLink[] }>(noteOptionsUrl(projectId))
  const [filter, setFilter] = useState('')
  let notes: { path: string; title: string }[] = references.map(path => ({ path, title: path }))
  if (state.status === 'ready') {
    const choices = state.data.notes.filter(note => note.path !== notePath)
    const paths = new Set(choices.map(note => note.path))
    notes = [...choices, ...notes.filter(note => !paths.has(note.path))]
  }
  const term = filter.trim().toLowerCase()
  const visible = notes.filter(note => `${note.title} ${note.path}`.toLowerCase().includes(term))
  function toggle(path: string, checked: boolean) {
    if (checked) {
      change([...references, path])
      return
    }
    change(references.filter(ref => ref !== path))
  }
  return <fieldset className="editor-references">
    <legend>Supporting notes</legend>
    <p className="field-hint">Choose records from this project to link from the skill. The files stay in place.</p>
    <label htmlFor="reference-filter" className="sr-only">Filter supporting notes</label>
    <input id="reference-filter" type="search" placeholder="Filter by title or path" value={filter} onChange={event => setFilter(event.target.value)} />
    <p className="field-hint" aria-live="polite">{references.length} selected</p>
    {state.status === 'loading' && <p className="field-hint" role="status">Loading supporting notes…</p>}
    {state.status === 'error' && <p className="field-hint">Couldn’t load supporting notes. <button className="text-button" type="button" onClick={state.retry}>Try again</button></p>}
    {state.status === 'ready' && visible.length === 0 && <p className="field-hint">No supporting notes match.</p>}
    {visible.length > 0 && <ul className="reference-options" role="list">{visible.map(note => <li key={note.path}>
      <label className="reference-option">
        <input type="checkbox" checked={references.includes(note.path)} onChange={event => toggle(note.path, event.target.checked)} />
        <span><strong>{note.title}</strong>{note.title !== note.path && <code>{note.path}</code>}</span>
      </label>
    </li>)}</ul>}
  </fieldset>
}

type SaveProblem = { status: 'conflict' } | { status: 'error'; error: string }

function ConflictReview({ projectId, path, accept }: {
  projectId: string; path: string; accept: (note: Note) => void
}) {
  const [open, setOpen] = useState(false)
  const reviewId = useId()
  const latest = useResource<Note>((open && noteApi(projectId, path)) || null)
  return <div className="editor-problem">
    <strong role="alert">This note changed after you started editing.</strong>
    <p>Your draft is still here. Review the saved version and merge any changes you want to keep.</p>
    {!open && <button className="text-button" type="button" aria-controls={reviewId} aria-expanded={false} onClick={() => setOpen(true)}>Review saved version</button>}
    <div className="conflict-review" id={reviewId} hidden={!open}>
      {open && latest.status === 'loading' && <p role="status">Opening saved version…</p>}
      {latest.status === 'error' && <p>{latest.error} <button className="text-button" type="button" onClick={latest.retry}>Try again</button></p>}
      {latest.status === 'ready' && <SavedVersion note={latest.data} accept={accept} />}
    </div>
  </div>
}

function SavedVersion({ note, accept }: { note: Note; accept: (note: Note) => void }) {
  return <>
    <h2>Saved version</h2>
    <p><strong>{note.title}</strong> · {recordTypeLabel[recordType(note)]}</p>
    {note.classification?.scope && <p>Directory scope · {note.classification.scope}</p>}
    {Boolean(note.classification?.references?.length) && <p>Supporting notes · {note.classification?.references?.join(', ')}</p>}
    <pre tabIndex={0} aria-label="Saved Markdown">{note.markdown}</pre>
    <p>Using this revision keeps your draft as written. Nothing is written until you select Save.</p>
    <button className="text-button" type="button" onClick={() => accept(note)}>Use this revision for my draft</button>
  </>
}

export default function NoteEditor({ projectId, note, onSaved, onCancel }: {
  projectId: string; note?: Note; onSaved: (note: Note) => void; onCancel: () => void
}) {
  const choices = recordTypes(note)
  const key = draftKey(projectId, note)
  const [savedNote, setSavedNote] = useState(note)
  const [draft, setDraft] = useState(() => restoreDraft(key, choices, startDraft(note)))
  const [savedLocally, setSavedLocally] = useState(true)
  const [saving, setSaving] = useState(false)
  const [problem, setProblem] = useState<SaveProblem>()
  const active = useRef(true)
  const dirty = !sameDraft(draft, startDraft(savedNote))
  const markdown = useDeferredValue(draft.markdown)
  const conflict = problem?.status === 'conflict' || Boolean(savedNote && draft.revision !== savedNote.revision)

  useEffect(() => {
    active.current = true
    return () => { active.current = false }
  }, [])

  useEffect(() => {
    if (dirty) {
      setSavedLocally(keepDraft(key, draft))
    } else {
      clearDraft(key)
    }
  }, [dirty, draft, key])

  useEffect(() => {
    if (!dirty || savedLocally) {
      return
    }
    function warn(event: BeforeUnloadEvent) {
      event.preventDefault()
      event.returnValue = true
    }
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [dirty, savedLocally])

  function change(fields: Partial<NoteDraft>) {
    setDraft(current => ({ ...current, ...fields }))
    if (problem?.status === 'error') {
      setProblem(undefined)
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (saving || conflict) {
      return
    }
    if (!draft.title.trim() || !draft.markdown.trim()) {
      setProblem({ status: 'error', error: 'Enter a title and a Markdown body.' })
      return
    }
    setSaving(true)
    setProblem(undefined)
    const result = await saveNote(projectId, noteInput(draft, savedNote))
    if (!active.current) {
      return
    }
    setSaving(false)
    if (result.status === 'saved') {
      clearDraft(key)
      onSaved(result.note)
      return
    }
    if (result.status === 'conflict' && !note) {
      setProblem({ status: 'error', error: 'The local service reported a conflicting save. Try again.' })
      return
    }
    setProblem(result)
  }

  function useSavedRevision(latest: Note) {
    setSavedNote(latest)
    setDraft(current => ({ ...current, revision: latest.revision }))
    setProblem(undefined)
  }

  function cancel() {
    clearDraft(key)
    onCancel()
  }

  return <form className="note-editor" onSubmit={submit}>
    <fieldset className="editor-fields" disabled={saving}>
      <div className="editor-identity">
        <div className="editor-field">
          <label htmlFor="editor-title">Title</label>
          <input id="editor-title" value={draft.title} maxLength={160} onChange={event => change({ title: event.target.value })} required />
        </div>
        <div className="editor-field">
          <label htmlFor="editor-type">Record type</label>
          <select id="editor-type" value={draft.type} onChange={event => change({ type: event.target.value as RecordType })} disabled={choices.length === 1}>
            {choices.map(type => <option key={type} value={type}>{recordTypeLabel[type]}</option>)}
          </select>
        </div>
      </div>
      {draft.type === 'instruction' && <div className="editor-field editor-scope">
        <label htmlFor="editor-scope">Directory scope</label>
        <input id="editor-scope" aria-describedby="editor-scope-help" value={draft.scope} placeholder="e.g. packages/payments" onChange={event => change({ scope: event.target.value })} />
        <p className="field-hint" id="editor-scope-help">Use a repository-relative directory, or leave blank for the whole project.</p>
      </div>}
      {draft.type === 'skill' && <SupportingNotes projectId={projectId} notePath={note?.path} references={draft.references} change={references => change({ references })} />}
      <div className="editor-body">
        <div className="editor-field">
          <label htmlFor="editor-markdown">Markdown</label>
          <textarea id="editor-markdown" value={draft.markdown} maxLength={80_000} onChange={event => change({ markdown: event.target.value })} required />
        </div>
        <section className="editor-field" aria-labelledby="preview-heading">
          <h2 id="preview-heading">Preview</h2>
          <div className="editor-preview">
            {!markdown.trim() && <p className="field-hint">Your formatted Markdown will appear here.</p>}
            {markdown.trim() && <Suspense fallback={<p className="field-hint" role="status">Rendering preview…</p>}>
              <Markdown projectId={projectId} notePath={note?.path ?? previewPaths[draft.type]} text={markdown} />
            </Suspense>}
          </div>
        </section>
      </div>
    </fieldset>
    <div className="editor-footer">
      {conflict && note && <ConflictReview projectId={projectId} path={note.path} accept={useSavedRevision} />}
      {problem?.status === 'error' && <div className="editor-problem" role="alert">
        <strong>Couldn’t save this record.</strong>
        <p>{problem.error} Your draft is still here.</p>
      </div>}
      <div className="editor-actions">
        <button className="action-primary" type="submit" disabled={saving || conflict}>
          {saving && 'Saving…'}{!saving && 'Save'}
        </button>
        <button className="text-button" type="button" onClick={cancel} disabled={saving}>Cancel</button>
        {dirty && savedLocally && <p className="field-hint">Draft kept in this tab until you save or cancel.</p>}
        {dirty && !savedLocally && <p className="field-hint">Draft storage is unavailable. Keep this tab open to retain your changes.</p>}
      </div>
    </div>
  </form>
}
