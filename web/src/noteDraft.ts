import { recordType } from './data'
import type { Note, NoteInput, RecordType } from './data'

export type NoteDraft = {
  type: RecordType
  title: string
  markdown: string
  scope: string
  references: string[]
  revision?: string
}

const storagePrefix = 'afterturn:note-draft:v1:'
const newNoteKey = 'new'
const memoryDrafts = new Map<string, NoteDraft>()

export function recordTypes(note?: Note): RecordType[] {
  if (note?.kind === 'decision') {
    return ['decision']
  }
  if (note) {
    return ['note', 'skill', 'instruction']
  }
  return ['note', 'decision', 'skill', 'instruction']
}

export function draftKey(projectId: string, note?: Note) {
  return `${storagePrefix}${projectId}:${note?.path ?? newNoteKey}`
}

export function startDraft(note?: Note): NoteDraft {
  if (!note) {
    return { type: 'note', title: '', markdown: '', scope: '', references: [] }
  }
  return {
    type: recordType(note),
    title: note.title,
    markdown: note.markdown,
    scope: note.classification?.scope ?? '',
    references: note.classification?.references ?? [],
    revision: note.revision,
  }
}

function isDraft(draft: Partial<NoteDraft> | null, types: RecordType[], isEdit: boolean): draft is NoteDraft {
  return draft != null
    && draft.type != null
    && types.includes(draft.type)
    && typeof draft.title === 'string'
    && typeof draft.markdown === 'string'
    && typeof draft.scope === 'string'
    && Array.isArray(draft.references)
    && draft.references.every(path => typeof path === 'string')
    && (!isEdit || typeof draft.revision === 'string')
}

export function restoreDraft(key: string, types: RecordType[], initial: NoteDraft): NoteDraft {
  const memory = memoryDrafts.get(key)
  if (memory) {
    return memory
  }
  try {
    const raw = window.sessionStorage.getItem(key)
    if (raw) {
      const draft: Partial<NoteDraft> | null = JSON.parse(raw)
      if (isDraft(draft, types, Boolean(initial.revision))) {
        return draft
      }
    }
  } catch {
    return initial
  }
  return initial
}

export function sameDraft(left: NoteDraft, right: NoteDraft) {
  return left.type === right.type
    && left.title === right.title
    && left.markdown === right.markdown
    && left.scope === right.scope
    && left.revision === right.revision
    && left.references.length === right.references.length
    && left.references.every((path, index) => path === right.references[index])
}

export function keepDraft(key: string, draft: NoteDraft) {
  try {
    window.sessionStorage.setItem(key, JSON.stringify(draft))
    memoryDrafts.delete(key)
    return true
  } catch {
    memoryDrafts.set(key, draft)
    return false
  }
}

export function clearDraft(key: string) {
  memoryDrafts.delete(key)
  try {
    window.sessionStorage.removeItem(key)
  } catch {
    return
  }
}

export function noteInput(draft: NoteDraft, note?: Note): NoteInput {
  const input: NoteInput = { kind: 'note', title: draft.title, markdown: draft.markdown }
  if (draft.type === 'decision') {
    input.kind = 'decision'
  }
  if (note) {
    input.path = note.path
    input.revision = draft.revision
  }
  if (draft.type === 'skill') {
    input.classification = { role: 'skill', references: draft.references }
  }
  if (draft.type === 'instruction') {
    input.classification = { role: 'instruction' }
    const scope = draft.scope.trim()
    if (scope) {
      input.classification.scope = scope
    }
  }
  if (draft.type === 'note' && note?.classification) {
    input.classification = { role: 'note' }
  }
  return input
}
