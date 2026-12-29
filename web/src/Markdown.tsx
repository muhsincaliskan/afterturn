import { createContext, useContext, useId, useState } from 'react'
import type { ReactNode } from 'react'
import ReactMarkdown from 'react-markdown'
import { Link } from 'react-router-dom'
import remarkGfm from 'remark-gfm'
import { attachmentUrl, httpUrl, isNotePath, noteUrl } from './data'

const attachmentPrefix = 'assets/'
const drawioSuffix = '.drawio'
const previewSuffixes = ['.svg', '.png']
const InsideLink = createContext(false)
const unsafePathCharacter = /[\/\\:?#\p{Cc}]/u
const externalLinkScheme = /^(?:ircs?|mailto|xmpp):/i

function localPath(notePath: string, target: string) {
  const resolved = notePath.split('/').slice(0, -1)
  for (const part of target.split('/')) {
    if (part === '.') {
      continue
    }
    if (part === '..') {
      if (resolved.length === 0) {
        return null
      }
      resolved.pop()
      continue
    }
    let segment: string
    try {
      segment = decodeURIComponent(part)
    } catch {
      return null
    }
    if (!segment || segment === '.' || segment === '..' || unsafePathCharacter.test(segment)) {
      return null
    }
    resolved.push(segment)
  }
  return resolved.join('/')
}

function fileName(path: string) {
  return path.slice(path.lastIndexOf('/') + 1)
}

function isDrawio(path: string) {
  return path.toLowerCase().endsWith(drawioSuffix)
}

function NoteAnchor({ href, title, children, projectId, notePath }: {
  href?: string; title?: string; children?: ReactNode; projectId: string; notePath: string
}) {
  if (!href) {
    return children
  }
  const label = <InsideLink.Provider value={true}>{children}</InsideLink.Provider>
  const external = httpUrl(href)
  if (external) {
    return <a href={external} title={title} rel="noreferrer">{label}</a>
  }
  if (href.startsWith('#') || externalLinkScheme.test(href)) {
    return <a href={href} title={title} rel="noreferrer">{label}</a>
  }
  const [target] = href.split('#', 1)
  const path = localPath(notePath, target)
  if (path?.startsWith(attachmentPrefix)) {
    if (isDrawio(path)) {
      return <DrawioLink projectId={projectId} path={path} title={title}>{label}</DrawioLink>
    }
    return <a href={attachmentUrl(projectId, path)} title={title}>{label}</a>
  }
  if (path && isNotePath(path)) {
    return <Link to={`${noteUrl(projectId, path)}${href.slice(target.length)}`} title={title}>{label}</Link>
  }
  return children
}

function NoteImage({ src, alt, title }: { src?: string; alt?: string; title?: string }) {
  const [failed, setFailed] = useState(false)
  if (!src || failed) {
    return <span className="note-image-unavailable"><strong>Image unavailable</strong>{alt && <span>{alt}</span>}</span>
  }
  return <img className="note-image" src={src} alt={alt ?? ''} title={title} decoding="async" loading="lazy" onError={() => setFailed(true)} />
}

type DiagramLocation = { projectId: string; path: string }

function DrawioPreview({ projectId, path, alt }: DiagramLocation & { alt: string }) {
  const [candidate, setCandidate] = useState(0)
  const suffix = previewSuffixes[candidate]
  if (!suffix) {
    return <span className="drawio-no-preview" role="status">No preview available.</span>
  }
  const src = attachmentUrl(projectId, path.slice(0, -drawioSuffix.length) + suffix)
  return <img key={src} className="note-image" src={src} alt={alt} decoding="async" loading="lazy" onError={() => setCandidate(value => value + 1)} />
}

function DrawioLink({ projectId, path, title, children }: DiagramLocation & { title?: string; children?: ReactNode }) {
  const [expanded, setExpanded] = useState(false)
  const previewId = useId()
  const name = fileName(path)
  let action = 'Preview diagram'
  if (expanded) {
    action = 'Hide preview'
  }
  return <span>
    <span className="drawio-actions">
      <a href={attachmentUrl(projectId, path)} download={name} title={title}>{children}<span className="sr-only"> (download original)</span></a>
      <button type="button" className="text-button" aria-label={`${action} for ${name}`} aria-controls={previewId} aria-expanded={expanded} onClick={() => setExpanded(value => !value)}>{action}</button>
    </span>
    <span className="drawio-preview" id={previewId} hidden={!expanded}>
      {expanded && <DrawioPreview projectId={projectId} path={path} alt={`Preview of ${name}`} />}
    </span>
  </span>
}

function DrawioEmbed({ projectId, path, alt, title }: DiagramLocation & { alt?: string; title?: string }) {
  const insideLink = useContext(InsideLink)
  const name = fileName(path)
  if (insideLink) {
    return alt || name
  }
  return <span>
    <span className="drawio-preview"><DrawioPreview projectId={projectId} path={path} alt={alt || name} /></span>
    <a href={attachmentUrl(projectId, path)} download={name} title={title}>Download {name}</a>
  </span>
}

export default function Markdown({ text, projectId, notePath }: { text: string; projectId: string; notePath: string }) {
  return (
    <div className="prose">
      <ReactMarkdown skipHtml remarkPlugins={[remarkGfm]}
        components={{
          h1: ({ node: _node, ...props }) => <h2 {...props} />,
          img: ({ src, alt, title }) => {
            const path = localPath(notePath, src ?? '')
            if (!path?.startsWith(attachmentPrefix)) {
              return <NoteImage alt={alt} title={title} />
            }
            if (isDrawio(path)) {
              return <DrawioEmbed key={path} projectId={projectId} path={path} alt={alt} title={title} />
            }
            const imageUrl = attachmentUrl(projectId, path)
            return <NoteImage key={imageUrl} src={imageUrl} alt={alt} title={title} />
          },
          a: ({ href, title, children }) => <NoteAnchor href={href} title={title} projectId={projectId} notePath={notePath}>{children}</NoteAnchor>,
          pre: ({ node: _node, ...props }) => <pre {...props} tabIndex={0} />,
          table: ({ node: _node, ...props }) => <div className="table-scroll" role="region" aria-label="Note table" tabIndex={0}><table {...props} /></div>,
        }}
      >{text}</ReactMarkdown>
    </div>
  )
}
