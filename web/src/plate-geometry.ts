import type { ProjectToday } from './data'

// The plate is one line. Each project is a fold in it: deeper holds more
// records, denser was saved to more recently. The line starts at the project
// used last and narrows towards the ones left alone.

export type Fold = {
  project: ProjectToday
  stroke: number
  pitch: number
  height: number
  // The two legs, in the direction the line runs, and where they start.
  from: number
  to: number
  top: number
  direction: 1 | -1
}
export type Plate = {
  folds: Fold[]
  rows: { first: ProjectToday; middle: number }[]
  width: number
  height: number
  margin: number
  fill: number
}

const oldest = 800
const levelHeight = 19

export function agePhrase(value?: string) {
  if (!value) return 'nothing saved'
  const days = (Date.now() - Date.parse(value)) / 86_400_000
  const ago = (count: number, unit: string) => `${count} ${unit}${count === 1 ? '' : 's'} ago`
  if (days < 1 / 24) return 'just now'
  if (days < 1) return ago(Math.floor(days * 24), 'hour')
  if (days < 14) return ago(Math.floor(days), 'day')
  if (days < 60) return ago(Math.floor(days / 7), 'week')
  if (days < 365) return ago(Math.floor(days / 30), 'month')
  return ago(Math.floor(days / 365), 'year')
}

// A short line has room to spare, so its folds hang deeper.
const depthFor = (count: number) => Math.min(2.4, Math.max(1, 1 + 1.4 * (60 - count) / 50))

function measure(project: ProjectToday, scale: number, depth: number): Fold {
  const days = project.last_saved ? Math.max(0, (Date.now() - Date.parse(project.last_saved)) / 86_400_000) : oldest
  const recency = Math.max(0, 1 - Math.log(1 + days) / Math.log(oldest))
  const stroke = scale * (1.3 + 11 * recency ** 1.35)
  return {
    project, stroke,
    pitch: 2 * (stroke * 1.2 + 2.1 * scale),
    height: scale * depth * (12 + 5.2 * Math.sqrt(Math.min(project.records, 400))),
    from: 0, to: 0, top: 0, direction: 1,
  }
}

function plan(projects: ProjectToday[], width: number, scale: number, labels: number): Plate {
  const margin = width > 600 && projects.length > 12 ? 100 : 0
  const usable = width - margin - 16 * scale
  const folds = projects.map(project => measure(project, scale, depthFor(projects.length)))
  const rows: { folds: Fold[]; span: number }[] = []
  for (let index = 0; index < folds.length;) {
    // Shorter at the top and bottom, like the outline of a lobe.
    const progress = (index + folds.length * .03) / folds.length
    const share = Math.max(.62, Math.max(0, 1 - Math.abs(2 * progress - .95) ** 2.8) ** .42)
    const row: Fold[] = []
    let span = 0
    while (index < folds.length && (!row.length || span + folds[index].pitch <= usable * share || (folds.length - index < 4 && span + folds[index].pitch <= usable))) {
      span += folds[index].pitch
      row.push(folds[index++])
    }
    const stretch = index < folds.length ? usable * share / span : 1
    for (const fold of row) fold.pitch *= stretch
    rows.push({ folds: row, span: span * stretch })
  }
  const swell = (rows.length > 1 ? 11 : 3) * scale
  const wave = (x: number) => swell * (Math.sin(x / width * 5.6 + .9) + .45 * Math.sin(x / width * 12 + 2))
  const marks: Plate['rows'] = []
  let y = labels * levelHeight + 8 + 6 * scale
  let edge = 0
  let direction: 1 | -1 = 1
  rows.forEach((row, index) => {
    const depth = Math.max(...row.folds.map(fold => fold.height))
    let start = rows.length === 1 ? margin + 8 * scale : margin + (width - margin - row.span) / 2
    if (index && index === rows.length - 1) {
      start = direction > 0 ? Math.min(edge, width - 6 * scale - row.span) : Math.max(margin + 6 * scale, edge - row.span)
    }
    let x = direction > 0 ? start : start + row.span
    for (const fold of row.folds) {
      fold.direction = direction
      fold.from = x + direction * fold.pitch / 4
      fold.to = x + direction * fold.pitch * 3 / 4
      fold.top = y + swell * 1.4 + wave(x + direction * fold.pitch / 2)
      x += direction * fold.pitch
    }
    marks.push({ first: row.folds[0].project, middle: y + swell * 1.4 + depth / 2 })
    edge = x
    y += depth + swell * .35 + 5 * scale
    direction = direction > 0 ? -1 : 1
  })
  const height = 2 * scale + Math.max(...folds.map(fold => fold.top + fold.height + fold.stroke / 2))
  return { folds, rows: marks, width, height, margin, fill: (rows.at(-1)?.span ?? 0) / usable }
}

/** The largest plate that fits, preferring one whose last row is not a stub. */
export function fitPlate(projects: ProjectToday[], width: number, room: number, labels: number): Plate {
  let fits: Plate | undefined
  let plate = plan(projects, width, .3, labels)
  // A handful of projects would look lost at the size that suits hundreds.
  const largest = 1.9
  for (let scale = largest; scale > .3; scale *= .96) {
    const next = plan(projects, width, scale, labels)
    if (next.height > room || next.folds.some(fold => Math.min(fold.from, fold.to) < 0 || Math.max(fold.from, fold.to) > width)) continue
    fits ??= next
    if (next.rows.length === 1 || next.fill > .5) { plate = next; break }
    if (next.height < fits.height * .8) { plate = fits; break }
  }
  return plate.height > room && fits ? fits : plate
}

/** The fold itself, and the same path continued to the start of the next one. */
export function foldPaths(fold: Fold, next?: Fold) {
  const round = fold.pitch / 4, bend = round * 1.33
  const top = fold.top + round, bottom = Math.max(top, fold.top + fold.height - round)
  const own = `M${fold.from} ${top}L${fold.from} ${bottom}C${fold.from} ${bottom + bend} ${fold.to} ${bottom + bend} ${fold.to} ${bottom}L${fold.to} ${top}`
  if (!next) return { own, joined: own }
  const start = next.top + next.pitch / 4
  if (next.direction === fold.direction) return { own, joined: `${own}C${fold.to} ${top - bend} ${next.from} ${start - bend} ${next.from} ${start}` }
  const outside = fold.to + fold.direction * fold.pitch / 2, drop = start - top
  return { own, joined: `${own}C${fold.to} ${top - bend} ${outside} ${top - bend} ${outside} ${top}C${outside} ${top + drop * .6} ${next.from} ${start - drop * .4} ${next.from} ${start}` }
}

/** Alternating line and gap widths that draw one stroke as parallel lines. */
export function lineWidths(stroke: number) {
  if (stroke < 3) return [Math.max(1.1, stroke * .55)]
  const pairs = Math.max(1, Math.min(6, Math.round((stroke + 1.7) / 5.4)))
  const gap = (stroke - 2 * pairs) / (2 * pairs - 1)
  return Array.from({ length: 2 * pairs }, (_, index) => stroke - 2 * (index >> 1) * (1 + gap) - (index % 2 ? 2 : 0))
}

export type Label = { fold: Fold; x: number; y: number }

/** Names above the plate, staggered so that no pointer crosses another name. */
export function placeLabels(plate: Plate, folds: Fold[], levels: number): Label[] {
  const placed: (Label & { level: number })[] = []
  for (const fold of [...folds].sort((a, b) => b.from - a.from)) {
    const x = (fold.from + fold.to) / 2, width = fold.project.project.name.length * 7.6 + 10
    const level = Math.max(-1, ...placed.filter(label => label.x < x + width).map(label => label.level)) + 1
    if (level >= levels || x + width > plate.width) continue
    placed.push({ fold, x, y: (levels - 1 - level) * levelHeight, level })
  }
  return placed.reverse()
}

export function nearestFold(plate: Plate, x: number, y: number) {
  let nearest = plate.folds[0], shortest = Infinity
  for (const fold of plate.folds) {
    const aside = Math.max(0, Math.abs(x - (fold.from + fold.to) / 2) - fold.pitch / 2)
    const above = y < fold.top ? fold.top - y : Math.max(0, y - fold.top - fold.height)
    const distance = aside * 1.6 + above
    if (distance < shortest) { shortest = distance; nearest = fold }
  }
  return nearest
}
