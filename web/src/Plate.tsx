import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { KeyboardEvent, PointerEvent } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { needsYou, projectUrl } from './data'
import type { ProjectToday } from './data'
import { rememberFold } from './unfold'
import { agePhrase, fitPlate, foldPaths, lineWidths, nearestFold, placeLabels } from './plate-geometry'
import type { Plate as Geometry } from './plate-geometry'

const narrow = () => window.matchMedia('(max-width: 54rem)').matches
const nameAll = 12
// A wide fold gets a groove when it is filled, or it reads as a blob.
const grooved = 13
const keySteps: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1, PageDown: 10, PageUp: -10 }

/** `hits` lights the projects a search matched; otherwise red marks what needs the developer. */
export function Plate({ projects, waiting, current, hits }: {
  projects: ProjectToday[]; waiting: Set<string>; current?: string; hits?: Set<string>
}) {
  const navigate = useNavigate()
  const box = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState<{ width: number; room: number; narrow: boolean }>()
  const ordered = useMemo(() => [...projects].sort((a, b) => (b.last_saved ?? '').localeCompare(a.last_saved ?? '')), [projects])
  const [peeked, setPeeked] = useState<string>()
  const pressed = useRef(false)
  const searching = hits !== undefined
  useLayoutEffect(() => {
    const element = box.current
    if (!element) return
    const update = () => {
      const width = element.clientWidth
      if (!width) return
      const small = narrow()
      const room = small ? (searching ? 130 : 290) : Math.max(260, window.innerHeight - 330)
      setSize(old => old && old.width === width && old.room === room ? old : { width, room, narrow: small })
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(element)
    window.addEventListener('resize', update)
    return () => { observer.disconnect(); window.removeEventListener('resize', update) }
  }, [searching])
  const levels = searching ? 0 : size?.narrow ? 2 : 3
  const plate = useMemo(() => size && fitPlate(ordered, size.width, size.room, levels), [ordered, size, levels])
  const needs = (item: ProjectToday) => needsYou(item) || waiting.has(item.project.id)
  const shown = ordered.find(item => item.project.id === (peeked ?? current)) ?? ordered[0]
  if (!shown) return null

  function open(id: string) {
    const path = box.current?.querySelector<SVGPathElement>(`[data-fold="${CSS.escape(id)}"]`)
    if (path) rememberFold(id, path)
    void navigate(projectUrl(id))
  }
  function at(event: { clientX: number; clientY: number }, geometry: Geometry) {
    const area = box.current!.querySelector('svg')!.getBoundingClientRect()
    return nearestFold(geometry, (event.clientX - area.left) * geometry.width / area.width, (event.clientY - area.top) * geometry.height / area.height).project.project.id
  }
  function move(event: PointerEvent, geometry: Geometry) {
    if (event.pointerType === 'mouse' || pressed.current) setPeeked(at(event, geometry))
  }
  function key(event: KeyboardEvent) {
    const index = ordered.indexOf(shown)
    if (event.key === 'Enter') return open(shown.project.id)
    const step = keySteps[event.key] ?? (event.key === 'Home' ? -ordered.length : event.key === 'End' ? ordered.length : 0)
    if (!step) return
    event.preventDefault()
    setPeeked(ordered[Math.max(0, Math.min(ordered.length - 1, index + step))].project.id)
  }
  return <section className="plate" aria-label="All projects" data-searching={searching || undefined}>
    <div className="peek">
      <div><strong>{shown.project.name}</strong><span>{agePhrase(shown.last_saved)}, {shown.records} {shown.records === 1 ? 'record' : 'records'}</span></div>
      {shown.project.id !== current && <button className="action-secondary" type="button" onClick={() => open(shown.project.id)}>Open<span className="sr-only"> {shown.project.name}</span></button>}
    </div>
    <div className="plate-box" ref={box}>
      {plate && <>
        <Drawing plate={plate} shown={shown.project.id} lit={item => hits ? hits.has(item.project.id) : needs(item)} searching={searching} />
        <div className="plate-touch" role="slider" tabIndex={0} aria-label="Browse projects, most recent first" aria-valuemin={1} aria-valuemax={ordered.length}
          aria-valuenow={ordered.indexOf(shown) + 1} aria-valuetext={shown.project.name} onKeyDown={key}
          onPointerDown={() => { pressed.current = true }} onPointerMove={event => move(event, plate)}
          onPointerUp={() => { pressed.current = false }} onPointerCancel={() => { pressed.current = false }}
          onPointerLeave={event => { pressed.current = false; if (event.pointerType === 'mouse') setPeeked(undefined) }}
          onClick={event => {
            const id = at(event, plate)
            const mouse = (event.nativeEvent as globalThis.PointerEvent).pointerType === 'mouse'
            // A finger covers several folds, so the first tap only names one.
            if (mouse || searching || id === peeked) open(id)
            else setPeeked(id)
          }} />
        {!searching && placeLabels(plate, plate.folds.filter(fold => ordered.length <= nameAll || needs(fold.project)), levels).map(({ fold, x, y }) =>
          <Link key={fold.project.project.id} className="plate-name" data-needs={needs(fold.project) || undefined} to={projectUrl(fold.project.project.id)}
            style={{ left: `${x / plate.width * 100}%`, top: y }}>{fold.project.project.name}</Link>)}
      </>}
    </div>
    <p className="plate-key">{hits
      ? `${hits.size === 1 ? '1 project has' : `${hits.size} projects have`} a match.`
      : 'Each fold is a project. Denser is more recent, deeper holds more, red needs you.'}</p>
  </section>
}

function Drawing({ plate, shown, lit, searching }: { plate: Geometry; shown: string; lit: (item: ProjectToday) => boolean; searching: boolean }) {
  const drawn = useMemo(() => plate.folds.map((fold, index) => ({ fold, ...foldPaths(fold, plate.folds[index + 1]), widths: lineWidths(fold.stroke) })), [plate])
  const layers = Math.max(...drawn.map(item => item.widths.length))
  const levels = searching ? 0 : narrow() ? 2 : 3
  const labels = searching ? [] : placeLabels(plate, plate.folds.filter(fold => plate.folds.length <= nameAll || lit(fold.project)), levels)
  // Every fold's outer line comes before any inner gap, so joints stay open.
  const lines = useMemo(() => Array.from({ length: layers }, (_, layer) => <g key={layer} className={layer % 2 ? 'gap' : 'line'}>
    {drawn.map(({ fold, joined, widths }) => widths[layer] && <path key={fold.project.project.id} d={joined} strokeWidth={widths[layer].toFixed(2)} />)}
  </g>), [drawn, layers])
  return <svg viewBox={`0 0 ${plate.width} ${plate.height}`} aria-hidden="true">
    {lines}
    {drawn.map(({ fold, own }) => {
      const { id } = fold.project.project
      const state = id === shown && !searching ? 'shown' : lit(fold.project) ? 'lit' : 'plain'
      return <g key={id} className="fold" data-state={state}>
        <path data-fold={id} d={own} strokeWidth={fold.stroke.toFixed(2)} />
        {state !== 'plain' && fold.stroke > grooved && <path className="gap" d={own} strokeWidth={(fold.stroke / 3).toFixed(2)} />}
      </g>
    })}
    {labels.map(({ fold, x, y }) => <path key={fold.project.project.id} className="pointer" data-needs={lit(fold.project) || undefined} d={`M${x} ${y + 18}V${fold.top + fold.pitch / 4}`} />)}
    {plate.margin > 0 && plate.rows.map(({ first, middle }) => <text key={first.project.id} x="0" y={middle + 4}>{agePhrase(first.last_saved)}</text>)}
  </svg>
}

