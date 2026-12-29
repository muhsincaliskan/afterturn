import { Link } from 'react-router-dom'
import { When, whenText } from './ui'
import { changedPassages } from './diff'
import { decisionStatusLabel, noteUrl } from './data'
import type { DecisionStatus, History, Note, Revision } from './data'

const statusLabel = (status?: string) => decisionStatusLabel[status as DecisionStatus]
const statusWord = (status?: string) => statusLabel(status)?.toLowerCase() ?? 'not recorded'

/** Moves the page through the versions of one record. `at` counts back from the current one. */
export function Versions({ revisions, at, onMove }: { revisions: Revision[]; at: number; onMove: (at: number) => void }) {
  if (revisions.length < 2) return null
  const last = revisions.length - 1
  const shown = revisions[at], older = revisions[at + 1]
  return <section className="versions" aria-label="Versions">
    <div className="version-track">
      <span aria-hidden="true">{whenText(revisions[last].at)}</span>
      <input type="range" min={0} max={last} step={1} value={last - at} aria-label="Version" aria-valuetext={`${at === 0 ? 'Current version' : `Version ${last - at + 1} of ${last + 1}`}, saved ${whenText(shown.at)}`}
        onChange={event => onMove(last - Number(event.target.value))} />
      <span aria-hidden="true">{whenText(revisions[0].at)}</span>
    </div>
    <p className="version-now">{at === 0 ? 'This is the current version' : <>You are reading an earlier version{shown.status && <>, {statusWord(shown.status)}</>}</>}, saved {shown.at ? <When value={shown.at} /> : 'at an unknown time'}.{at > 0 && <> <button className="text-button" type="button" onClick={() => onMove(0)}>Back to current</button></>}</p>
    {older ? <Change key={at} revision={shown} older={older} /> : <p className="muted">This is the oldest known version.</p>}
  </section>
}

function Change({ revision, older }: { revision: Revision; older: Revision }) {
  const passages = revision.diff ? changedPassages(revision.diff) : []
  return <div className="version-change" role="group" aria-label="What changed in this version">
    {revision.title !== older.title && <p>Title was “{older.title}”.</p>}
    {revision.status !== older.status && <p>Status went from {statusWord(older.status)} to {statusWord(revision.status)}.</p>}
    {passages.map((pieces, index) => <p key={index} className="passage">{pieces.map(({ kind, text }, piece) =>
      kind === 'added' ? <ins key={piece}>{text}</ins> : kind === 'removed' ? <del key={piece}>{text}</del> : text)}</p>)}
  </div>
}

export function RecordHistory({ id, note, history: { chain, handoffs, files, commit, revisions, versioned } }: { id: string; note: Note; history: History }) {
  const oneVersion = revisions.length < 2
  if (!chain.length && !handoffs.length && !files.length && !commit) return null
  return <section className="history" aria-labelledby="history-heading">
    <h2 id="history-heading">How it got here</h2>
    {chain.length > 0 && <>
      <h3>Decisions that replaced each other</h3>
      <ol className="history-chain">{chain.map(link => <li key={link.path} aria-current={link.path === note.path || undefined}>
        {link.path === note.path ? <strong>{link.title}</strong> : <Link to={noteUrl(id, link.path)}>{link.title}</Link>}
        <span>{link.path === note.path && 'This record. '}{statusLabel(link.status)}{link.updated && <>{link.status ? ', saved ' : 'Saved '}<When value={link.updated} /></>}</span>
      </li>)}</ol>
    </>}
    {(files.length > 0 || commit) && <>
      <h3>In the code</h3>
      {files.length > 0 && <FileList files={files} />}
      {commit && <p className="history-note">Written at commit <code title={commit}>{commit.slice(0, 9)}</code></p>}
    </>}
    {handoffs.length > 0 && <>
      <h3>Handoffs that used it</h3>
      <ul className="history-handoffs">{handoffs.map(handoff => <li key={handoff.id}>
        <p><strong>{handoff.goal}</strong></p>
        <p className="history-note">{handoff.agent}, <When value={handoff.recorded_at} />{handoff.commit && <>, at <code title={handoff.commit}>{handoff.commit.slice(0, 9)}</code></>}</p>
        {handoff.changed_files.length > 0 && <details><summary>{handoff.changed_files.length === 1 ? '1 changed file' : `${handoff.changed_files.length} changed files`} seen in Git</summary><FileList files={handoff.changed_files} /></details>}
      </li>)}</ul>
    </>}
    {oneVersion ? !versioned && <p className="history-note">Earlier versions need the vault to be in Git.</p>
      : <p className="history-note">There is one version per sync. Saves between two syncs are not kept apart.</p>}
  </section>
}

function FileList({ files }: { files: string[] }) {
  return <ul className="history-files">{files.map(file => <li key={file}><code>{file}</code></li>)}</ul>
}
