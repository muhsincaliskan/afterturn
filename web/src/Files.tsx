import { useState } from 'react'
import { Link, useParams, useSearchParams } from 'react-router-dom'
import { Icon } from './icons'
import { Loading, PageTitle, Problem, RecordList, When } from './ui'
import { fileCardApi, fileContentUrl, filesApi, fileUrl, projectUrl, useResource } from './data'
import type { FileCard, FileLink } from './data'

const shownAtFirst = 6
const extension = (file: string) => /\.([^./\\]+)$/.exec(file)?.[1].toLowerCase() ?? ''
const pictures = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'avif']
const pages = ['html', 'htm']
const words: Record<string, string> = { html: 'HTML page', htm: 'HTML page', svg: 'Drawing', pdf: 'PDF', drawio: 'draw.io diagram' }
const fileKind = (file: string) => words[extension(file)] ?? (pictures.includes(extension(file)) ? 'Image' : extension(file).toUpperCase() || 'File')
const place = { repo: 'in the repo', afterturn: 'in Afterturn' }

/** The latest files of a project, or those a search matched. */
export function Files({ id, query }: { id: string; query?: string }) {
  const state = useResource<{ artifacts: FileCard[] }>(filesApi(id, query))
  const [every, setEvery] = useState(false)
  if (state.status === 'loading') return null
  if (state.status === 'error') return <p className="muted">The files could not be read. <button className="text-button" type="button" onClick={state.retry}>Try again</button></p>
  const files = state.data.artifacts, hidden = every ? 0 : files.length - shownAtFirst
  if (!files.length) return null
  return <section className="section" aria-labelledby="files-heading">
    <h2 id="files-heading">Files</h2>
    <Shelf id={id} items={files.slice(0, every ? undefined : shownAtFirst)} />
    {hidden > 0 && <button className="text-button" type="button" onClick={() => setEvery(true)}>Show {hidden} more</button>}
  </section>
}

export function Shelf({ id, items }: { id: string; items: (FileLink & Partial<FileCard>)[] }) {
  return <ul className="shelf">{items.map(file => <li key={file.path}><Link to={fileUrl(id, file.path)}>
    <Thumbnail id={id} file={file} />
    <strong>{file.title}</strong>
    <span>{fileKind(file.repo_file)} {place[file.kept_in]}{(file.superseded_by ?? file.latest) && ', replaced'}{file.updated && <>, <When value={file.updated} /></>}</span>
  </Link></li>)}</ul>
}

function Thumbnail({ id, file }: { id: string; file: FileLink & Partial<FileCard> }) {
  const [failed, setFailed] = useState(false)
  const type = extension(file.repo_file)
  // A card from the list says when the file is not on this computer.
  const present = !('repo_state' in file) || Boolean(file.open_at)
  if (present && !failed && pictures.includes(type)) return <span className="thumbnail"><img src={fileContentUrl(id, file.path)} alt="" loading="lazy" onError={() => setFailed(true)} /></span>
  // No scripts here: a page of small previews should not run any.
  if (present && pages.includes(type)) return <span className="thumbnail"><iframe src={fileContentUrl(id, file.path)} title={`Preview of ${file.title}`} sandbox="" loading="lazy" tabIndex={-1} aria-hidden="true" /></span>
  return <span className="thumbnail" data-blank="">{type || 'file'}</span>
}

export function FileRoute({ names }: { names: Map<string, string> }) {
  const { projectId = '' } = useParams()
  const [query] = useSearchParams()
  const path = query.get('path') ?? ''
  return <FilePage key={`${projectId}:${path}`} id={projectId} path={path} project={names.get(projectId) ?? projectId} />
}

function FilePage({ id, path, project }: { id: string; path: string; project: string }) {
  const state = useResource<FileCard>(fileCardApi(id, path))
  return <div className="page file-page">
    <nav aria-label="Breadcrumb"><Link className="back-link" to={projectUrl(id)}><Icon name="left" />Back to {project}</Link></nav>
    {state.status === 'loading' && <Loading text="Opening the file…" />}
    {state.status === 'error' && <Problem message={state.error} retry={state.retry} />}
    {state.status === 'ready' && <Card id={id} file={state.data} />}
  </div>
}

function Card({ id, file }: { id: string; file: FileCard }) {
  const type = extension(file.repo_file), url = fileContentUrl(id, file.path)
  const state = file.kept_in === 'afterturn' ? file.copy_state : file.repo_state
  return <article>
    <header className="reading-head"><PageTitle>{file.title}</PageTitle>
      <p>{fileKind(file.repo_file)}, kept {place[file.kept_in]}{file.updated && <>, recorded <When value={file.updated} /></>}</p></header>
    {file.latest && <p className="superseded">A newer version replaced this one. <Link to={fileUrl(id, file.latest)}>Open the latest</Link></p>}
    <div className="file-body">
      <div>
        {!file.open_at ? <p className="file-missing">The file is not on this computer.</p>
          : pictures.includes(type) ? <img className="file-view" src={url} alt={file.title} />
            : pages.includes(type) ? <iframe className="file-view" src={url} title={file.title} sandbox="allow-scripts" />
              : <p className="file-missing">There is no preview for this kind of file.</p>}
        {file.open_at && <p><a href={url} target="_blank" rel="noreferrer">Open the file<Icon name="external" /></a></p>}
      </div>
      <div>
        <p className="file-text">{file.description}</p>
        <dl className="decision-details" aria-label="File details">
          <div><dt>{file.kept_in === 'repo' ? 'In the repo' : 'Came from'}</dt><dd><code>{file.repo_file}</code></dd></div>
          <div><dt>Version</dt><dd>{file.latest ? 'Replaced by a newer one' : 'Latest'}{state === 'changed' && <span className="file-changed">, but the file changed after it was described</span>}</dd></div>
          {file.kept_in === 'afterturn' && file.repo_state === 'changed' && <div><dt>Repo copy</dt><dd className="file-changed">Differs from this one</dd></div>}
          {file.commit && <div><dt>Commit</dt><dd><code title={file.commit}>{file.commit.slice(0, 9)}</code></dd></div>}
        </dl>
        {file.records.length > 0 && <section className="section" aria-labelledby="belongs-heading">
          <h2 id="belongs-heading">Belongs to</h2>
          <RecordList items={file.records.map(note => ({ ...note, project_id: id }))} empty="" />
        </section>}
      </div>
    </div>
  </article>
}
