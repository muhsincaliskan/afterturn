import { useEffect, useState } from 'react'

export type Project = { id: string; name: string; has_repo: boolean }
export type Git = { branch: string | null; commit: string; dirty: boolean }
export type Handoff = {
  id: string
  recorded_at: string
  agent: string
  goal: string
  changes: string
  verification: { command: string; result: string } | null
  next_step: string
  observed_git: Git | null
}
export type NoteKind = 'note' | 'decision'
export type RecordType = NoteKind | 'skill' | 'instruction'
export type Classification = { role: Exclude<RecordType, 'decision'>; scope?: string | null; references?: string[] | null }
export type NoteLink = { path: string; title: string; kind: NoteKind; classification?: Classification | null; updated?: string; status?: DecisionStatus; superseded_by?: string; shared?: boolean }
export type DecisionStatus = 'proposed' | 'accepted' | 'superseded'
export type Decision = {
  status?: DecisionStatus | null
  source?: string | null
  related_projects?: string[] | null
  superseded_by?: string | null
}
export type Origin = { handoff: string; agent: string; learned_at: string; commit?: string }
export type Note = NoteLink & { markdown: string; revision: string; decision?: Decision | null; origin?: Origin; artifacts?: FileLink[] }
export type Revision = { vault_commit?: string; at?: string; title: string; status?: string; diff?: string }
export type History = {
  chain: NoteLink[]
  handoffs: { id: string; agent: string; recorded_at: string; goal: string; commit?: string; changed_files: string[] }[]
  files: string[]
  commit?: string
  revisions: Revision[]
  versioned: boolean
}
export type FileLink = { path: string; title: string; repo_file: string; kept_in: 'repo' | 'afterturn'; superseded_by?: string }
type FileState = 'same' | 'changed' | 'missing' | 'unknown'
export type FileCard = FileLink & {
  description: string
  mime_type: string
  repo_state: FileState
  copy_state?: FileState
  open_at?: string
  commit?: string
  updated?: string
  records: NoteLink[]
  latest?: string
  replaced?: string[]
}
export type Near = { file: string; reason: 'names_file' | 'names_folder' | 'changed_in_handoff' }
export type Suggestion = Origin & { id: string; project_id: string; title: string; text: string }
export type NoteInput = {
  kind: NoteKind
  title: string
  markdown: string
  path?: string
  revision?: string
  classification?: Classification
}
export type Tool = {
  id: string
  kind: 'skill' | 'mcp' | 'plugin'
  name: string
  source: string
  usage: string
}
export type Latest = {
  handoff: Handoff | null
  current_git: Git | null
  ref_state: 'same_ref' | 'moved_ref' | 'unknown'
  commits_since?: number
}
export type ProjectToday = { project: Project; latest: Latest; records: number; last_saved?: string; checkout?: string }
export type TodayView = { projects: ProjectToday[]; suggestions: Suggestion[]; recent: (NoteLink & { project_id: string })[] }
export type SyncStatus = { enabled: boolean; remote: boolean; synced_at: string | null; error: string | null }
export type Setup = { version: string; command: string; app: boolean; home: string | null; remote: string | null; identity: boolean }
export type ProjectView = {
  project: Project
  checkout?: string
  latest: Latest
  earlier: Handoff[]
  notes: NoteLink[]
  local_skills: NoteLink[]
  instructions: NoteLink[]
  tools: Tool[]
}

export const personalProject = 'personal'
export const recordTypeLabel: Record<RecordType, string> = {
  note: 'Note', decision: 'Decision', skill: 'Local skill', instruction: 'Instruction',
}

export const decisionStatusLabel: Record<DecisionStatus, string> = {
  proposed: 'Proposed', accepted: 'Accepted', superseded: 'Superseded',
}

/** Git moved on, so the last handoff no longer describes the project. */
export const needsYou = ({ latest }: ProjectToday) => latest.ref_state === 'moved_ref'

export function movedText({ ref_state, commits_since }: Latest) {
  if (ref_state === 'same_ref') return 'No commits since'
  if (ref_state !== 'moved_ref') return null
  if (!commits_since) return 'Branch or commit changed since'
  return `${commits_since} ${commits_since === 1 ? 'commit' : 'commits'} since`
}

export function recordType(note: NoteLink): RecordType {
  return note.classification?.role ?? note.kind
}

type State<T> =
  | { status: 'loading' }
  | { status: 'ready'; data: T }
  | { status: 'error'; error: string }

export function useResource<T>(url: string | null) {
  const [revision, retry] = useState(0)
  const [stored, setStored] = useState<{ url: string | null; revision: number; state: State<T> }>()
  useEffect(() => {
    if (!url) return
    const controller = new AbortController()
    const client = async () => {
      try {
        const response = await fetch(url, { signal: controller.signal })
        const body = await response.json()
        if (!response.ok) throw new Error(typeof body.error === 'string' ? body.error : 'This request could not be completed.')
        if (!controller.signal.aborted) setStored({ url, revision, state: { status: 'ready', data: body as T } })
      } catch (error) {
        if (controller.signal.aborted) return
        const message = error instanceof TypeError || error instanceof SyntaxError
          ? 'The local Afterturn service could not be reached. Check that it is running.'
          : error instanceof Error ? error.message : 'This request could not be completed.'
        setStored({ url, revision, state: { status: 'error', error: message } })
      }
    }
    void client()
    return () => controller.abort()
  }, [url, revision])
  // While the same view reloads, keep showing what it had.
  const current = stored && stored.url === url && (stored.revision === revision || stored.state.status === 'ready')
  const state: State<T> = current ? stored.state : { status: 'loading' }
  return { ...state, retry: () => retry(value => value + 1) }
}

export const projectUrl = (id: string) => `/projects/${encodeURIComponent(id)}`
export const projectApi = (id: string) => `/api${projectUrl(id)}`
export const noteUrl = (id: string, path: string) =>
  `${projectUrl(id)}/note?${new URLSearchParams({ path })}`
export const noteApi = (id: string, path: string) =>
  `${projectApi(id)}/note?${new URLSearchParams({ path })}`
export const historyApi = (id: string, path: string) =>
  `${projectApi(id)}/history?${new URLSearchParams({ path })}`
export const versionApi = (id: string, path: string, commit: string) =>
  `${projectApi(id)}/version?${new URLSearchParams({ path, commit })}`
export const filesApi = (id: string, query = '') => `${projectApi(id)}/artifacts${query && `?${new URLSearchParams({ q: query })}`}`
export const fileCardApi = (id: string, path: string) => `${projectApi(id)}/artifacts/card?${new URLSearchParams({ path })}`
export const fileContentUrl = (id: string, path: string) => `${projectApi(id)}/artifacts/file?${new URLSearchParams({ path })}`
export const fileUrl = (id: string, path: string) => `${projectUrl(id)}/file?${new URLSearchParams({ path })}`
export const noteOptionsUrl = (id: string) => `${projectApi(id)}/note-options`
export const newNoteUrl = (id: string) => `${projectUrl(id)}/note/new`
export const editNoteUrl = (id: string, path: string) =>
  `${projectUrl(id)}/note/edit?${new URLSearchParams({ path })}`
export const attachmentUrl = (id: string, path: string) =>
  `${projectApi(id)}/attachment?${new URLSearchParams({ path })}`

type SaveNoteResult =
  | { status: 'saved'; note: Note }
  | { status: 'conflict' }
  | { status: 'error'; error: string }

export async function saveNote(id: string, input: NoteInput): Promise<SaveNoteResult> {
  try {
    const response = await fetch(`${projectApi(id)}/note`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
    if (response.status === 409) {
      return { status: 'conflict' }
    }
    const body = await response.json().catch(() => null)
    if (response.ok && typeof body?.path === 'string') {
      return { status: 'saved', note: body as Note }
    }
    if (typeof body?.error === 'string') {
      return { status: 'error', error: body.error }
    }
    return { status: 'error', error: 'The local service did not confirm the save.' }
  } catch {
    return { status: 'error', error: 'Could not reach the local Afterturn service.' }
  }
}

export async function shareNote(id: string, { path, revision }: Note, shared: boolean): Promise<string | null> {
  try {
    const response = await fetch(`${projectApi(id)}/share`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path, revision, shared }),
    })
    if (response.ok) return null
    const body = await response.json().catch(() => null)
    return typeof body?.error === 'string' ? body.error : 'The local service did not confirm this.'
  } catch {
    return 'Could not reach the local Afterturn service.'
  }
}

/** Change the home itself. Returns what went wrong, if anything. */
export async function postHome(url: '/api/sync' | '/api/setup/remote', body: object): Promise<string | null> {
  try {
    const response = await fetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
    if (response.ok) return null
    const answer = await response.json().catch(() => null)
    return typeof answer?.error === 'string' ? answer.error : 'The local service did not confirm this.'
  } catch {
    return 'Could not reach the local Afterturn service.'
  }
}

export type ReviewAction = 'keep' | 'discard' | 'restore'

export async function reviewSuggestion({ project_id, id }: Suggestion, action: ReviewAction): Promise<{ path?: string; error?: string }> {
  try {
    const response = await fetch(`${projectApi(project_id)}/learned/${encodeURIComponent(id)}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action }),
    })
    const body = await response.json().catch(() => null)
    if (response.ok) return { path: body?.path }
    return { error: typeof body?.error === 'string' ? body.error : 'The local service did not confirm this.' }
  } catch {
    return { error: 'Could not reach the local Afterturn service.' }
  }
}

const httpScheme = /^https?:\/\//i
const recordPath = /^(?:notes|decisions)\/[^./\\:?#%\p{Cc}][^/\\:?#%\p{Cc}]*\.md$/u

export function isNotePath(path: string) {
  return recordPath.test(path)
}

export function httpUrl(value?: string | null) {
  if (!value || !httpScheme.test(value)) {
    return null
  }
  try {
    const url = new URL(value)
    if (url.username || url.password) {
      return null
    }
    return url.href
  } catch {
    return null
  }
}

export function externalTools(tools: Tool[], skills: NoteLink[], projectId: string, origin: string) {
  if (skills.length === 0) {
    return tools
  }
  const paths = new Set(skills.map(skill => skill.path))
  const noteRoute = `${projectUrl(projectId)}/note`
  return tools.filter(tool => {
    if (tool.kind !== 'skill') {
      return true
    }
    const source = httpUrl(tool.source)
    if (!source) {
      return true
    }
    const url = new URL(source)
    const [path] = url.searchParams.getAll('path')
    return url.origin !== origin || url.pathname !== noteRoute || url.hash !== '' || url.searchParams.size !== 1 || !paths.has(path)
  })
}
