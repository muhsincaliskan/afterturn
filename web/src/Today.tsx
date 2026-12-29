import { useState } from 'react'
import { Link } from 'react-router-dom'
import { ContinueWith } from './ContinueWith'
import { Plate } from './Plate'
import { PageTitle, RecordList, SearchResults, When, useSearch } from './ui'
import { movedText, needsYou, projectUrl } from './data'
import type { ProjectToday, TodayView } from './data'

const shownAtFirst = 8
const movedAtFirst = 3
const longStep = 110

export function TodayPage({ today, names }: { today: TodayView; names: Map<string, string> }) {
  const { search, setSearch } = useSearch()
  if (search) return <GlobalSearch key={search} search={search} today={today} names={names} onClear={() => setSearch('')} />
  return <Standing today={today} names={names} />
}

export const waitingProjects = (today: TodayView) => new Set(today.suggestions.map(item => item.project_id))

function GlobalSearch({ search, today, names, onClear }: { search: string; today: TodayView; names: Map<string, string>; onClear: () => void }) {
  const [found, setFound] = useState<string[]>([])
  const words = search.toLocaleLowerCase().split(/\s+/)
  const named = today.projects.filter(({ project }) => words.every(word => project.name.toLocaleLowerCase().includes(word)))
  const known = new Set(today.projects.map(item => item.project.id))
  const hits = new Set([...named.map(item => item.project.id), ...found.filter(id => known.has(id))])
  return <div className="page split searching">
    <SearchResults url="/api/search" search={search} onClear={onClear} projects={named} onFound={setFound} project={note => names.get(note.project_id) ?? note.project_id} />
    <aside><Plate projects={today.projects} waiting={waitingProjects(today)} hits={hits} /></aside>
  </div>
}

function Standing({ today, names }: { today: TodayView; names: Map<string, string> }) {
  const [every, setEvery] = useState(false)
  const lead = today.projects.find(item => item.latest.handoff)
  const others = today.projects.filter(item => item !== lead)
  const hidden = every ? 0 : others.length - shownAtFirst
  return <div className="page split today">
    <div className="lead">{lead ? <Lead item={lead} /> : <>
      <PageTitle>No handoffs yet</PageTitle>
      <p>They appear here when an agent saves one. Run <code>afterturn hooks --apply</code> once, and agents are asked for a handoff when they change a project.</p>
    </>}</div>
    <div className="follow">
      <Attention today={today} lead={lead} />
      {others.length > 0 && <section aria-labelledby="projects-heading">
        <h2 id="projects-heading">{lead ? 'Other projects' : 'Projects'}</h2>
        <ul className="rows">{others.slice(0, every ? undefined : shownAtFirst).map(({ project, latest }) => <li key={project.id}><Link to={projectUrl(project.id)}>
          <strong>{project.name}</strong>
          {latest.handoff && <When value={latest.handoff.recorded_at} />}
          <span>{latest.handoff?.next_step ?? 'No handoff yet'}</span>
        </Link></li>)}</ul>
        {hidden > 0 && <button className="text-button" type="button" onClick={() => setEvery(true)}>Show {hidden} more</button>}
      </section>}
    </div>
    <aside>
      <Plate projects={today.projects} waiting={waitingProjects(today)} current={lead?.project.id} />
      <section className="recent" aria-labelledby="recent-heading">
        <h2 id="recent-heading">Recently saved</h2>
        <RecordList items={today.recent.map(note => ({ ...note, project: names.get(note.project_id) ?? note.project_id }))} empty="Decisions and notes appear here after they are saved through Afterturn." />
      </section>
    </aside>
  </div>
}

function Lead({ item: { project, latest, checkout } }: { item: ProjectToday }) {
  const handoff = latest.handoff!
  const moved = movedText(latest)
  return <>
    <p>Next in <Link to={projectUrl(project.id)}>{project.name}</Link></p>
    <PageTitle long={handoff.next_step.length > longStep}>{handoff.next_step}</PageTitle>
    <p className="standing">{handoff.agent} handed over <When value={handoff.recorded_at} />{handoff.verification ? ' and reported a check.' : ' without a check.'} {moved && <span data-moved={latest.ref_state === 'moved_ref' || undefined}>{moved} then.</span>}</p>
    <ContinueWith checkout={checkout} last={handoff.agent} />
  </>
}

function Attention({ today, lead }: { today: TodayView; lead?: ProjectToday }) {
  const [every, setEvery] = useState(false)
  const waiting = today.suggestions.length, from = waitingProjects(today).size
  const moved = today.projects.filter(item => item !== lead && needsYou(item))
  const hidden = every ? 0 : moved.length - movedAtFirst
  if (!waiting && !moved.length) return null
  return <section aria-label="Needs you">
    <ul className="rows attention">
      {waiting > 0 && <li><Link to="/findings"><strong>Sort {waiting === 1 ? '1 finding' : `${waiting} findings`}</strong><span>From {from === 1 ? '1 project' : `${from} projects`}. Agents see only what you keep.</span></Link></li>}
      {moved.slice(0, every ? undefined : movedAtFirst).map(({ project, latest }) => <li key={project.id}><Link to={projectUrl(project.id)}>
        <strong>{latest.commits_since ? `${latest.commits_since} ${latest.commits_since === 1 ? 'commit' : 'commits'} in ${project.name} ${latest.commits_since === 1 ? 'has' : 'have'} no handoff` : `${project.name} moved to another branch or commit`}</strong>
        <span>The next agent will not know why.</span>
      </Link></li>)}
    </ul>
    {hidden > 0 && <button className="text-button" type="button" onClick={() => setEvery(true)}>Show {hidden} more</button>}
  </section>
}
