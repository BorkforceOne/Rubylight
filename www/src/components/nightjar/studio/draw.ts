/** The studio's instruments as SVG paths: the same code draws them when the site is built and while someone plays. */

import { type App, corners, type Point, Reach, response, type Zones } from '@/lib/pad.ts'

/** A dial's full tilt, in the drawing's own units. */
export const radius = 100
/** The length of the response curve's sides. */
export const side = 240

const n = (value: number) => Number(value.toFixed(1))
const circle = (r: number) => `M${n(r)} 0A${n(r)} ${n(r)} 0 1 1 ${n(-r)} 0A${n(r)} ${n(r)} 0 1 1 ${n(r)} 0Z`

/** The ring between the outer dead zone and the rim; empty without one. */
export const rim = (outer: number) => (outer > 0 ? circle(radius) + circle(radius * (1 - outer / 100)) : '')

/** The response as a hill: its line, and the ground below it. */
export function hill(app: App, zones: Pick<Zones, 'inner' | 'outer'>): { line: string; ground: string } {
  const points = corners(app, zones).map(([x, y]) => `${n(x * side)} ${n(side - y * side)}`)
  const line = `M${points.join('L')}`
  return { line, ground: `${line}V${side}H0Z` }
}

/** Where the two handles on the response sit. */
export function handles(app: App, zones: Pick<Zones, 'inner' | 'outer'>): { inner: Point; outer: Point } {
  const inner = zones.inner / 100
  const limit = 1 - zones.outer / 100
  // Below zero the first handle climbs the edge: that's how far the smallest movement is lifted.
  return { inner: inner >= 0 ? [inner * side, side] : [0, side + inner * side], outer: [limit * side, side - response(app, limit, zones) * side] }
}

export interface Mark {
  x: number
  y: number
  /** When, in milliseconds. */
  at: number
}

/** A stick's way of the last moments, cut into pieces that can fade one by one. The newest piece comes first. */
export function trail(marks: readonly Mark[], now: number, pieces: number, lasts: number): string[] {
  const cut: string[] = Array.from({ length: pieces }, () => '')
  let open = -1
  for (let i = marks.length - 1; i > 0; i--) {
    const a = marks[i]
    const b = marks[i - 1]
    if (!a || !b) continue
    const piece = Math.floor(((now - a.at) / lasts) * pieces)
    if (piece >= pieces) break
    const at = Math.max(0, piece)
    if (at !== open) {
      cut[at] += `M${n(a.x * radius)} ${n(a.y * radius)}`
      open = at
    }
    cut[at] += `L${n(b.x * radius)} ${n(b.y * radius)}`
  }
  return cut
}

/** The outline of how far a stick got, as far as it is known. */
export function reachLine(far: Float32Array): string {
  let d = ''
  let open = false
  for (let i = 0; i <= Reach.parts; i++) {
    const tilt = far[i % Reach.parts] ?? 0
    if (!tilt) {
      open = false
      continue
    }
    const angle = ((i + 0.5) / Reach.parts) * 2 * Math.PI
    d += `${open ? 'L' : 'M'}${n(Math.cos(angle) * tilt * radius)} ${n(Math.sin(angle) * tilt * radius)}`
    open = true
  }
  return d
}
