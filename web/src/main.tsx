import { Suspense, lazy, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { BrowserRouter, Link, NavLink, Route, Routes, useMatch, useNavigate, useParams, useSearchParams } from 'react-router-dom'
import '@fontsource-variable/archivo/wdth.css'
import { RecordHistory, Versions } from './RecordHistory'
import { ContinueWith } from './ContinueWith'
import { FileRoute, Files, Shelf } from './Files'
import { FindingsPage } from './Findings'
import { Plate } from './Plate'
import { ProjectLine } from './ProjectLine'
import { SetupPage } from './Setup'
import { TodayPage, waitingProjects } from './Today'
import { Icon } from './icons'
import { Loading, PageTitle, Problem, RecordList, SearchForm, SearchResults, When, useRefreshOnReturn, useSearch } from './ui'
import type { ListedRecord } from './ui'
import { decisionStatusLabel, editNoteUrl, externalTools, historyApi, httpUrl, isNotePath, movedText, newNoteUrl, noteApi, noteOptionsUrl, noteUrl, personalProject, projectApi, projectUrl, recordType, shareNote, useResource, versionApi } from './data'
import type { Classification, Decision, Git, Handoff, History, Latest, Note, NoteLink, Project, ProjectView, RecordType, SyncStatus, TodayView, Tool } from './data'
import './style.css'

const Markdown = lazy(() => import('./Markdown'))
const NoteEditor = lazy(() => import('./NoteEditor'))
const emptyProjects: Project[] = []

function Shell() {
  const projects = useResource<{ projects: Project[] }>('/api/projects')
  const today = useResource<TodayView>('/api/today')
  // Counts syncs started on the setup page, so the header shows their result.
  const [syncs, setSyncs] = useState(0)
  const onSync = () => setSyncs(count => count + 1)
  useRefreshOnReturn(today.retry)
  const registry = projects.status === 'ready' ? projects.data.projects : emptyProjects
  const names = useMemo(() => new Map(registry.map(project => [project.id, project.name])), [registry])
  const ready = (render: (view: TodayView) => ReactNode) =>
    today.status === 'loading' ? <div className="page"><Loading text="Opening your vault…" /></div>
      : today.status === 'error' ? <div className="page"><Problem message={today.error} retry={today.retry} /></div>
        : render(today.data)
  const view = today.status === 'ready' ? today.data : undefined
  return <>
    <a className="skip" href="#main">Skip to content</a>
    <header className="top">
      <Link to="/" className="brand" aria-label="Afterturn home">Afterturn</Link>
      <SiteSearch names={names} />
      <nav aria-label="Main"><NavLink to={projectUrl(personalProject)}>Personal notes</NavLink><NavLink to="/setup">Setup</NavLink></nav>
      <SyncState key={syncs} />
    </header>
    <main id="main" tabIndex={-1}>
      <Routes>
        <Route index element={ready(data => data.projects.length ? <TodayPage today={data} names={names} /> : <SetupPage onSync={onSync} />)} />
        <Route path="setup" element={<SetupPage onSync={onSync} />} />
        <Route path="findings" element={ready(data => <FindingsPage items={data.suggestions} names={names} onChange={today.retry} />)} />
        <Route path="projects/:projectId" element={<ProjectRoute today={view} />} />
        <Route path="projects/:projectId/file" element={<FileRoute names={names} />} />
        <Route path="projects/:projectId/note" element={<NoteRoute projects={registry} />} />
        <Route path="projects/:projectId/note/new" element={<EditorRoute projects={registry} mode="new" />} />
        <Route path="projects/:projectId/note/edit" element={<EditorRoute projects={registry} mode="edit" />} />
        <Route path="*" element={<div className="page reading"><PageTitle>Page not found</PageTitle><Link to="/">Go to Today</Link></div>} />
      </Routes>
    </main>
  </>
}

// A project's own page searches that project; everywhere else searches all.
function SiteSearch({ names }: { names: Map<string, string> }) {
  const project = useMatch('/projects/:projectId')?.params.projectId
  const home = useMatch('/')
  const navigate = useNavigate()
  const { search, setSearch } = useSearch()
  const name = project && (project === personalProject ? 'Personal notes' : names.get(project) ?? 'this project')
  if (project) return <SearchForm label={`Search ${name}`} placeholder={`Search ${name}`} search={search} onSearch={setSearch} />
  return <SearchForm label="Search every project" placeholder="Search every project" search={home ? search : ''}
    onSearch={value => { if (home) setSearch(value); else void navigate(value ? `/?${new URLSearchParams({ q: value })}` : '/') }} />
}

function SyncState() {
  const state = useResource<SyncStatus>('/api/sync')
  useRefreshOnReturn(state.retry)
  if (state.status !== 'ready') return null
  const { enabled, remote, synced_at, error } = state.data
  if (error) return <details className="sync-state sync-failed">
    <summary><Icon name="alert" />Sync stopped</summary>
    <div className="sync-body"><p>{error}</p>
      {synced_at && <p>Last synced <When value={synced_at} />.</p>}</div>
  </details>
  if (!enabled || !remote || !synced_at) return <p className="sync-state">Stored on this computer</p>
  return <p className="sync-state">Synced <When value={synced_at} /></p>
}

function ProjectRoute({ today }: { today?: TodayView }) {
  const { projectId = '' } = useParams()
  return <ProjectPage key={projectId} id={projectId} today={today} />
}

function ProjectPage({ id, today }: { id: string; today?: TodayView }) {
  const state = useResource<ProjectView>(projectApi(id))
  const { search, setSearch } = useSearch()
  useRefreshOnReturn(state.retry)
  const personal = id === personalProject
  const plate = today && today.projects.length > 0 && !personal && <Plate projects={today.projects} waiting={waitingProjects(today)} current={id} />
  if (state.status === 'loading') return <div className="page split project"><div className="lead"><Loading /></div><aside>{plate}</aside></div>
  if (state.status === 'error') return <div className="page split project"><div className="lead"><Problem message={state.error} retry={state.retry} /></div><aside>{plate}</aside></div>
  const view = state.data
  const { project, latest, earlier, notes, tools, local_skills = [], instructions = [] } = view
  const listed = (items: NoteLink[]) => items.map(note => ({ ...note, project_id: id }))
  if (search) return <div className={personal ? 'page' : 'page split project'}>
    <SearchResults key={search} url={`${projectApi(id)}/search`} search={search} onClear={() => setSearch('')} place={personal ? 'Personal notes' : project.name} project={() => undefined}>
      {!personal && <Files id={id} query={search} />}
      <p><Link to={`/?${new URLSearchParams({ q: search })}`}>Search every project for this</Link></p>
    </SearchResults>
    {!personal && <aside>{plate}</aside>}
  </div>
  const decisions = notes.filter(note => note.kind === 'decision')
  // What applies comes first, then what it replaced.
  decisions.sort((a, b) => Number(a.status === 'superseded') - Number(b.status === 'superseded'))
  const plain = notes.filter(note => note.kind !== 'decision')
  const waiting = today?.suggestions.filter(item => item.project_id === id).length ?? 0
  return <div className={personal ? 'page' : 'page split project'}>
    <div className="lead">
      {!personal && <ProjectLine view={view} />}
      <header className="page-head">
        <PageTitle>{personal ? 'Personal notes' : project.name}</PageTitle>
        <Link className="action-secondary" to={newNoteUrl(id)}>Add record</Link>
      </header>
      {personal && <p className="muted">Yours, across every project. Open a note to give it to agents.</p>}
      {!personal && <HandoffPanel latest={latest} earlier={earlier} checkout={view.checkout} />}
      {waiting > 0 && <p><Link to="/findings">Sort {waiting === 1 ? '1 finding' : `${waiting} findings`} from this project</Link></p>}
    </div>
    <div className="follow">
      {!personal && <Files id={id} />}
      {notes.length === 0 && <section className="section" aria-labelledby="notes-heading"><h2 id="notes-heading">Decisions and notes</h2><p className="empty-text">No notes yet. Add a record to get started.</p></section>}
      {decisions.length > 0 && <LocalRecords headingId="decisions-heading" title="Decisions" items={listed(decisions)} />}
      {plain.length > 0 && <LocalRecords headingId="notes-heading" title="Notes" items={listed(plain)} />}
    </div>
    <aside>
      {plate}
      <div className="beside">
        {latest.handoff && <Verification handoff={latest.handoff} />}
        {latest.handoff && <GitDetails recorded={latest.handoff.observed_git} current={latest.current_git} state={latest.ref_state} moved={movedText(latest)} />}
        <LocalRecords headingId="instructions-heading" title="Instructions" items={listed(instructions)} empty="No instructions yet." />
        <ToolPanel localSkills={listed(local_skills)} tools={externalTools(tools, local_skills, id, window.location.origin)} personal={personal} />
      </div>
    </aside>
  </div>
}

function HandoffPanel({ latest, earlier, checkout }: { latest: Latest; earlier: Handoff[]; checkout?: string }) {
  const { handoff } = latest
  if (!handoff) return <section aria-labelledby="handoff-heading" className="handoff">
    <h2 id="handoff-heading">No handoff yet</h2>
    <p className="empty-text">Run <code>afterturn hooks --apply</code> once, and agents are asked for a handoff when they change this project. The goal and next step appear here.</p>
  </section>
  return <section aria-labelledby="handoff-heading" className="handoff">
    <h2 id="handoff-heading">Next step</h2>
    <p className="next-step" data-long={handoff.next_step.length > 110 || undefined}>{handoff.next_step}</p>
    <p className="muted">{handoff.agent} handed over <When value={handoff.recorded_at} />.</p>
    <ContinueWith checkout={checkout} last={handoff.agent} />
    <h3>Goal</h3>
    <p className="goal">{handoff.goal}</p>
    <details className="changes"><summary>What changed</summary><p>{handoff.changes}</p></details>
    {earlier.length > 0 && <details className="earlier"><summary>Earlier handoffs</summary>
      <ol>{earlier.map(item => <li key={item.id}>
        <p className="muted">{item.agent}, <When value={item.recorded_at} /></p>
        <p><strong>{item.goal}</strong></p>
        <p>{item.changes}</p>
      </li>)}</ol>
    </details>}
  </section>
}

function Verification({ handoff }: { handoff: Handoff }) {
  return <div className="evidence-block"><h2>Last verification</h2>
    {handoff.verification ? <>
      <p className="evidence-caption">Agent-reported result</p>
      <code className="command">{handoff.verification.command}</code>
      <p className="verification-result">{handoff.verification.result}</p>
    </> : <p className="muted">No verification reported.</p>}
  </div>
}

function GitDetails({ recorded, current, state, moved }: { recorded: Git | null; current: Git | null; state: Latest['ref_state']; moved: string | null }) {
  return <div className="evidence-block git">
    <h2>Local Git</h2>
    {state === 'moved_ref' && <p className="ref-warning"><Icon name="alert" />{moved} this handoff.</p>}
    {recorded && <dl>
      <div><dt>Saved branch</dt><dd><code>{recorded.branch ?? 'Detached HEAD'}</code></dd></div>
      <div><dt>Saved commit</dt><dd><code title={recorded.commit}>{recorded.commit.slice(0, 9)}</code></dd></div>
      <div><dt>Saved worktree</dt><dd>{recorded.dirty ? 'Uncommitted changes' : 'Clean'}</dd></div>
      {state === 'moved_ref' && current && <div><dt>Current ref</dt><dd><code>{current.branch ?? 'Detached HEAD'} · {current.commit.slice(0, 9)}</code></dd></div>}
      {current && current.dirty !== recorded.dirty && <div><dt>Current worktree</dt><dd>{current.dirty ? 'Uncommitted changes' : 'Clean'}</dd></div>}
    </dl>}
    {state === 'unknown' && <p className="muted">Git comparison unavailable.</p>}
    {state === 'same_ref' && <p className="ref-same"><Icon name="check" />Branch and commit match.</p>}
  </div>
}

function LocalRecords({ headingId, title, items, empty = '' }: {
  headingId: string; title: string; items: ListedRecord[]; empty?: string
}) {
  return <section className="section" aria-labelledby={headingId}>
    <h2 id={headingId}>{title}</h2>
    <RecordList items={items} empty={empty} typed />
  </section>
}

const toolLabel: Record<Tool['kind'], string> = { skill: 'Skill', mcp: 'MCP server', plugin: 'Plugin' }
function ToolPanel({ localSkills, tools, personal }: { localSkills: ListedRecord[]; tools: Tool[]; personal: boolean }) {
  return <section className="section tools" aria-labelledby="tools-heading">
    <h2 id="tools-heading">Tools</h2>
    {(localSkills.length > 0 || personal) && <div className="tool-group">
      <h3>Local skills</h3>
      <RecordList items={localSkills} empty="No local skills yet." />
    </div>}
    {localSkills.length > 0 && tools.length > 0 && <h3 className="tool-group">External references</h3>}
    {tools.length > 0 && <ul className="tool-list">{tools.map(tool => <li key={tool.id}>
      <div className="tool-name"><a href={tool.source} rel="noreferrer">{tool.name}<Icon name="external" /></a></div>
      <div className="tool-kind">{toolLabel[tool.kind]}</div>
      <p>{tool.usage}</p>
    </li>)}</ul>}
    {!personal && tools.length === 0 && localSkills.length === 0 && <p className="empty-text">No tools linked. An agent can register a skill, MCP server, or plugin for this project.</p>}
  </section>
}

function NoteRoute({ projects }: { projects: Project[] }) {
  const { projectId = '' } = useParams()
  const [query] = useSearchParams()
  const path = query.get('path')
  return <NotePage key={`${projectId}:${path}`} id={projectId} path={path} projects={projects} />
}

const noteKindLabel: Record<RecordType, string> = {
  note: 'Markdown note', decision: 'Project decision', skill: 'Local skill', instruction: 'Instruction',
}

function DecisionDetails({ id, decision, projects }: { id: string; decision?: Decision | null; projects: Project[] }) {
  const { status, source, related_projects, superseded_by } = decision ?? {}
  const sourceUrl = httpUrl(source)
  const related = related_projects ?? []
  const owner = projects.find(project => project.id === id)?.name ?? id
  let sourceDisplay: ReactNode = source
  if (sourceUrl && source) {
    sourceDisplay = <a className="decision-source" href={sourceUrl} rel="noreferrer">{source}<Icon name="external" /></a>
  }
  return <dl className="decision-details" aria-label="Decision details">
    <div><dt>Owner</dt><dd>{owner}</dd></div>
    {status && <div><dt>Status</dt><dd><span className="decision-status" data-status={status}>{decisionStatusLabel[status]}</span></dd></div>}
    {source && <div><dt>Source</dt><dd>{sourceDisplay}</dd></div>}
    {related.length > 0 && <div><dt>Related projects</dt><dd><ul role="list">{related.map(projectId => <li key={projectId}>
      <Link to={projectUrl(projectId)}>{projects.find(project => project.id === projectId)?.name ?? projectId}</Link>
    </li>)}</ul></dd></div>}
    {superseded_by?.startsWith('decisions/') && isNotePath(superseded_by) && <div><dt>Superseded by</dt><dd><Link to={noteUrl(id, superseded_by)}>View successor</Link></dd></div>}
  </dl>
}

function ClassificationDetails({ id, classification }: { id: string; classification: Classification }) {
  if (classification.role === 'instruction') {
    return <dl className="decision-details" aria-label="Instruction details">
      <div><dt>Directory scope</dt><dd>{classification.scope || 'Whole project'}</dd></div>
    </dl>
  }
  const references = classification.references?.filter(isNotePath) ?? []
  if (classification.role !== 'skill' || references.length === 0) {
    return null
  }
  return <SkillReferences id={id} paths={references} />
}

function SkillReferences({ id, paths }: { id: string; paths: string[] }) {
  const options = useResource<{ notes: NoteLink[] }>(noteOptionsUrl(id))
  const titles = new Map<string, string>()
  if (options.status === 'ready') {
    for (const note of options.data.notes) {
      titles.set(note.path, note.title)
    }
  }
  return <dl className="decision-details" aria-label="Skill details">
    <div><dt>Supporting notes</dt><dd><ul role="list">{paths.map(path => <li key={path}>
      <Link to={noteUrl(id, path)}>{titles.get(path) ?? path}</Link>
    </li>)}</ul></dd></div>
  </dl>
}

function NotePage({ id, path, projects }: { id: string; path: string | null; projects: Project[] }) {
  const state = useResource<Note>(path && noteApi(id, path))
  const history = useResource<History>(path && historyApi(id, path))
  const [at, setAt] = useState(0)
  const revisions = history.status === 'ready' ? history.data.revisions : []
  const commit = at > 0 ? revisions[at]?.vault_commit : undefined
  const past = useResource<{ markdown: string }>(path && commit ? versionApi(id, path, commit) : null)
  let title = 'Afterturn'
  if (state.status === 'ready') {
    title = `${state.data.title} · Afterturn`
  }
  useEffect(() => {
    document.title = title
    return () => { document.title = 'Afterturn' }
  }, [title])
  let backLabel = 'Back to project'
  if (id === personalProject) {
    backLabel = 'Back to personal notes'
  }
  return <div className="page reading note-page">
    <div className="toolbar">
      <nav aria-label="Breadcrumb"><Link className="back-link" to={projectUrl(id)}><Icon name="left" />{backLabel}</Link></nav>
      {state.status === 'ready' && <Link className="action-secondary" to={editNoteUrl(id, state.data.path)}>Edit record</Link>}
    </div>
    {!path && <PageTitle>Note not found</PageTitle>}
    {path && state.status === 'loading' && <Loading text="Opening note…" />}
    {state.status === 'error' && <Problem message={state.error} retry={state.retry} />}
    {state.status === 'ready' && <article>
      <header className="reading-head"><PageTitle>{state.data.title}</PageTitle><p>{noteKindLabel[recordType(state.data)]}{state.data.updated && <>, saved <When value={state.data.updated} /></>}</p>
        {state.data.origin && <p>Learned by {state.data.origin.agent} during a handoff, <When value={state.data.origin.learned_at} />{state.data.origin.commit && <>, at <code>{state.data.origin.commit.slice(0, 7)}</code></>}</p>}
        {id === personalProject && <ShareToggle note={state.data} onChange={state.retry} />}
      </header>
      <div className="note-body"><div>
      {state.data.kind === 'decision' && <DecisionDetails id={id} decision={state.data.decision} projects={projects} />}
      {state.data.classification && <ClassificationDetails id={id} classification={state.data.classification} />}
      <Versions revisions={revisions} at={at} onMove={setAt} />
      {commit && past.status === 'loading' && <Loading text="Opening this version…" />}
      {commit && past.status === 'error' && <Problem message={past.error} retry={past.retry} />}
      {(!commit || past.status === 'ready') && <Suspense fallback={<Loading text="Rendering note…" />}>
        <Markdown projectId={id} notePath={state.data.path} text={commit && past.status === 'ready' ? past.data.markdown : state.data.markdown} />
      </Suspense>}
      </div><div className="note-side">
      {state.data.artifacts && <section className="section" aria-labelledby="files-heading"><h2 id="files-heading">Files</h2><Shelf id={id} items={state.data.artifacts} /></section>}
      {history.status === 'error' && <p className="history-failed">The history could not be read. <button className="text-button" type="button" onClick={history.retry}>Try again</button></p>}
      {history.status === 'ready' && <RecordHistory id={id} note={state.data} history={history.data} />}
      </div></div>
    </article>}
  </div>
}

// Only this switch decides; an agent's edit leaves it as it is.
function ShareToggle({ note, onChange }: { note: Note; onChange: () => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  async function change(shared: boolean) {
    setBusy(true)
    setError(await shareNote(personalProject, note, shared))
    setBusy(false)
    onChange()
  }
  return <div className="share-toggle">
    <label><input type="checkbox" checked={note.shared ?? false} aria-disabled={busy} aria-describedby="share-hint" onChange={event => { if (!busy) void change(event.target.checked) }} />Give to agents in every project</label>
    <p id="share-hint">Its text is sent when a session starts, and so reaches that agent’s model provider.</p>
    {error && <p className="share-error" role="alert">{error}</p>}
  </div>
}

type EditorMode = 'new' | 'edit'

function EditorRoute({ projects, mode }: { projects: Project[]; mode: EditorMode }) {
  const { projectId = '' } = useParams()
  const [query] = useSearchParams()
  let path: string | null = null
  if (mode === 'edit') {
    path = query.get('path')
  }
  const projectName = projects.find(project => project.id === projectId)?.name ?? projectId
  return <EditorPage key={`${projectId}:${mode}:${path}`} id={projectId} path={path} mode={mode} projectName={projectName} />
}

function EditorPage({ id, path, mode, projectName }: {
  id: string; path: string | null; mode: EditorMode; projectName: string
}) {
  const navigate = useNavigate()
  const state = useResource<Note>(path && noteApi(id, path))
  let heading = 'New record'
  let backUrl = projectUrl(id)
  let backLabel = 'Back to project'
  if (mode === 'edit') {
    heading = 'Edit record'
  }
  if (path) {
    backUrl = noteUrl(id, path)
    backLabel = 'Back to record'
  }
  useEffect(() => {
    document.title = `${heading} · Afterturn`
    return () => { document.title = 'Afterturn' }
  }, [heading])
  function saved(note: Note) {
    navigate(noteUrl(id, note.path), { replace: true })
  }
  function cancel() {
    navigate(backUrl, { replace: true })
  }
  return <div className="page reading editor-page">
    <div className="toolbar">
      <nav aria-label="Breadcrumb"><Link className="back-link" to={backUrl}><Icon name="left" />{backLabel}</Link></nav>
    </div>
    <header className="reading-head"><PageTitle>{heading}</PageTitle><p>Markdown record in {projectName}</p></header>
    {mode === 'edit' && !path && <p className="empty-text">Open a saved record to edit it.</p>}
    {path && state.status === 'loading' && <Loading text="Opening record…"/>}
    {state.status === 'error' && <Problem message={state.error} retry={state.retry} />}
    <Suspense fallback={<Loading text="Opening editor…" />}>
      {mode === 'new' && <NoteEditor projectId={id} onSaved={saved} onCancel={cancel} />}
      {state.status === 'ready' && <NoteEditor projectId={id} note={state.data} onSaved={saved} onCancel={cancel} />}
    </Suspense>
  </div>
}

createRoot(document.getElementById('root')!).render(<BrowserRouter><Shell /></BrowserRouter>)
