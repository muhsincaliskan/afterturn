// Straightens the fold that was opened into the line on the project's page.
type Flight = { id: string; at: number; points: [number, number][]; stroke: number }
let flight: Flight | undefined
const samples = 48
const patience = 900
const duration = 480

export function rememberFold(id: string, path: SVGPathElement) {
  flight = undefined
  const screen = path.getScreenCTM()
  if (!screen || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const length = path.getTotalLength()
  flight = {
    id, at: performance.now(), stroke: Number(path.getAttribute('stroke-width')) * screen.a,
    points: Array.from({ length: samples + 1 }, (_, index) => {
      const { x, y } = path.getPointAtLength(length * index / samples)
      return [x * screen.a + screen.e, y * screen.d + screen.f]
    }),
  }
}

export function landFold(id: string, line: SVGSVGElement) {
  const from = flight
  flight = undefined
  if (!from || from.id !== id || performance.now() - from.at > patience) return
  const area = line.getBoundingClientRect()
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  const drawn = document.createElementNS('http://www.w3.org/2000/svg', 'polyline')
  svg.setAttribute('class', 'unfolding')
  svg.setAttribute('aria-hidden', 'true')
  svg.append(drawn)
  document.body.append(svg)
  line.style.opacity = '0'
  const started = performance.now()
  let frame = 0
  const finish = () => { cancelAnimationFrame(frame); svg.remove(); line.style.opacity = '' }
  const step = (now: number) => {
    const time = Math.min(1, Math.max(0, (now - started) / duration))
    const eased = time < .5 ? 4 * time ** 3 : 1 - (-2 * time + 2) ** 3 / 2
    drawn.setAttribute('points', from.points.map(([x, y], index) => {
      const left = area.left + area.width * (1 - index / samples), middle = area.top + area.height / 2
      return `${x + (left - x) * eased},${y + (middle - y) * eased}`
    }).join(' '))
    drawn.setAttribute('stroke-width', String(from.stroke + (2 - from.stroke) * eased))
    if (time < 1) frame = requestAnimationFrame(step)
    else finish()
  }
  frame = requestAnimationFrame(step)
  return finish
}
