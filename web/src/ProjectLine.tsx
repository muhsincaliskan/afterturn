import { useLayoutEffect, useRef } from 'react'
import { When, whenText } from './ui'
import { movedText } from './data'
import type { ProjectView } from './data'
import { landFold } from './unfold'

const most = 90

// The project's fold, straightened: one mark per record in the order it was
// saved, a tall one for a handoff, and a broken end for work nobody described.
export function ProjectLine({ view }: { view: ProjectView }) {
  const line = useRef<SVGSVGElement>(null)
  const { id } = view.project
  useLayoutEffect(() => line.current ? landFold(id, line.current) : undefined, [id])
  const handoffs = [...view.earlier, ...(view.latest.handoff ? [view.latest.handoff] : [])]
  const saved = [...view.notes, ...(view.local_skills ?? []), ...(view.instructions ?? [])]
  const marks = [...handoffs.map(item => ({ at: item.recorded_at, handoff: true })), ...saved.flatMap(note => note.updated ? [{ at: note.updated, handoff: false }] : [])]
    .sort((a, b) => a.at.localeCompare(b.at)).slice(-most)
  if (!marks.length) return null
  const moved = view.latest.ref_state === 'moved_ref'
  const end = moved ? 900 : 1000, step = end / marks.length
  return <div className="project-line">
    <svg ref={line} viewBox="0 0 1000 28" preserveAspectRatio="none" role="img" aria-label={`${marks.length} latest records in order, ${handoffs.length} of them recent handoffs`}>
      <path className="base" d={`M0 14H${end}`} />
      {moved && <path className="broken" d={`M${end} 14H1000`} />}
      {marks.map((mark, index) => <path key={index} className={mark.handoff ? 'handoff-mark' : 'record-mark'} d={mark.handoff ? `M${step * (index + .5)} 2V26` : `M${step * (index + .5)} 8V20`} />)}
    </svg>
    <p><span>{whenText(marks[0].at) !== whenText(marks.at(-1)!.at) && <When value={marks[0].at} />}</span><span data-moved={moved || undefined}>{moved ? movedText(view.latest) + ' the last handoff' : <When value={marks.at(-1)!.at} />}</span></p>
  </div>
}
