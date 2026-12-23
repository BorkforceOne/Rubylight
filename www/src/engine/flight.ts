/** How the picture changes screens: it lifts off the glass, folds into the Nightjar, flies, and opens on the next one.
 *  Everything here depends only on how far along it is, from 0 to 1, so the page can play it forwards and backwards. */

import { type Lens, ray, spot } from './lens.ts'
import { type Vec3, add, clamp, cross, mix, scale, step, sub, unit } from './math.ts'
import type { Panel } from './screens.ts'
import type { Pose } from './sheet.ts'
import { type Turn, about, basis, between, times, turned } from './turn.ts'

/** One handover at its natural pace, in seconds. */
export const natural = 1.9
/** Shares of a handover: the sheet folds until the first, flies until the second, then opens. */
export const folded = 0.326
export const arrived = 0.726

/** Runs smoothly through given values without ever overshooting them. */
export function through(keys: readonly (readonly [number, number])[]) {
  const n = keys.length
  const at = (i: number) => keys[i] as readonly [number, number]
  const slope = Array.from({ length: n - 1 }, (_, i) => (at(i + 1)[1] - at(i)[1]) / (at(i + 1)[0] - at(i)[0]))
  const lean = Array.from({ length: n }, (_, i) => {
    const [a, b] = [slope[i - 1], slope[i]]
    if (a === undefined || b === undefined || a * b <= 0) return 0
    return (2 * a * b) / (a + b)
  })
  return (t: number) => {
    if (t <= at(0)[0]) return at(0)[1]
    if (t >= at(n - 1)[0]) return at(n - 1)[1]
    let i = 0
    while (at(i + 1)[0] < t) i++
    const [x0, y0] = at(i)
    const [x1, y1] = at(i + 1)
    const w = x1 - x0
    const k = (t - x0) / w
    const [k2, k3] = [k * k, k * k * k]
    return y0 * (2 * k3 - 3 * k2 + 1) + (lean[i] as number) * w * (k3 - 2 * k2 + k) + y1 * (3 * k2 - 2 * k3) + (lean[i + 1] as number) * w * (k3 - k2)
  }
}

const degrees = Math.PI / 180
const ms = (v: number) => v / 1900
export const corners = through([[0, 0], [ms(140), 118], [ms(265), 180], [ms(1610), 180], [ms(1730), 104], [ms(1850), 0]])
export const ridge = through([[ms(250), 0], [ms(300), 4], [ms(380), 30], [ms(500), 65], [ms(620), 84], [ms(1000), 86], [ms(1380), 84], [ms(1500), 40], [ms(1610), 3], [ms(1650), 0]])
export const ears = through([[ms(250), 0], [ms(300), 6], [ms(380), 42], [ms(500), 78], [ms(620), 84], [ms(1380), 84], [ms(1500), 44], [ms(1610), 5], [ms(1650), 0]])

/** How brightly the room that the picture leaves is still lit, and how brightly the next one already is. */
export const leaving = (h: number) => clamp(1 - h / 0.19) ** 1.5
export const arriving = (h: number) => step(0.835, 0.985, h)
/** Nobody walks through the house: whoever plays is gone when the light is out, and waits in the dark at the next screen. */
export const gone = (h: number) => 1 - step(0.15, 0.26, h)
export const waiting = (h: number) => step(0.3, 0.4, h)

/** Where something is in the window: x and y from 0 to 1, the logarithm of its distance, and that of its share of the window's width. */
type Spot = readonly [x: number, y: number, away: number, share: number]

/** Where a handover starts: on a screen, or in the air where another one was broken off. */
export type Start = { panel: Panel } | { spot: Spot; at: number }

export interface Air {
  /** The middle of the free part of the window, and how wide it is. */
  x: number
  y: number
  wide: number
  /** Real time in seconds, for the beat of the wings. */
  time: number
  /** 1 on the way there, -1 on the way back; the bird turns round. */
  way: number
  /** True when the window moves far during the flight. */
  far: boolean
}

export class Flight {
  /** Where the bird was last seen. */
  last: Spot = [0.5, 0.5, 0, -1]

  /** The sheet when the handover from `a` to `b` is `h` along, for the window `lens`. */
  pose(h: number, a: Start, b: Panel, lens: Lens, aspect: number, air: Air): Pose {
    const fly = clamp((h - folded) / (arrived - folded))
    // in the window: from the screen to a place in front of the camera, and on to the next screen
    const from = 'panel' in a ? this.before(a.panel, lens, aspect, h) : a.spot
    const to = this.before(b, lens, aspect, 1 - h)
    const begin = 'panel' in a ? 0.17 : a.at
    const off = step(begin, begin + 0.33, h)
    const on = air.far ? step(0.7, 0.93, h) : step(0.62, 0.92, h)
    const side = Math.sign(to[0] - from[0]) || 1
    const swing = Math.sin(fly * Math.PI)
    const beat = air.time * 2 * Math.PI * 2.6
    const lift = Math.sin(beat - 0.9) * 0.006 * swing
    const here: Spot = [
      air.x + (fly - 0.5) * 0.22 * air.wide * side,
      air.y + 0.06 * Math.cos(fly * Math.PI * 1.15) + lift,
      Math.log(2.1),
      Math.log(air.wide * 0.54),
    ]
    const now = [0, 1, 2, 3].map((i) => mix(mix(from[i as 0], here[i as 0], off), to[i as 0], on)) as unknown as Spot
    this.last = now
    const away = Math.exp(now[2])
    const at = add(lens.eye, scale(ray(lens, aspect, now[0] * 2 - 1, now[1] * 2 - 1), away))
    const wide = Math.exp(now[3]) * lens.span * away

    // which way it looks: at the screens like the glass, in the air along its path, leaning into the turn
    const start = 'panel' in a ? facing(a.panel) : flying(side, 0.2, air)
    const end = facing(b)
    const free = flying(side, fly, air)
    const stir = through([[0, 0], [ms(140), 1], [ms(500), 1.7], [ms(620), 1]])(h) * (1 - step(0.8, 0.98, h))
    let q = between(start, free, step(folded - 0.05, folded + 0.16, h))
    q = between(q, end, step(arrived - 0.16, arrived + 0.03, h))
    q = times(q, times(about(0, 1, 0, -10 * stir * side), about(1, 0, 0, 6 * Math.min(stir, 1))))
    const flap = Math.sin(beat) * step(0.02, 0.2, fly) * (1 - step(0.86, 1, fly))
    return {
      at, wide,
      right: turned(q, [1, 0, 0]),
      down: turned(q, [0, -1, 0]),
      out: turned(q, [0, 0, 1]),
      corners: corners(h) * degrees,
      ridge: ridge(h) * degrees,
      ears: (ears(h) + 24 * flap) * degrees,
    }
  }

  /** A sheet lying before its screen, lifting off the glass as it folds. */
  private before(panel: Panel, lens: Lens, aspect: number, h: number): Spot {
    const k = step(0, 0.24, h)
    const lift = panel.width * (0.006 + 0.03 * step(0, 0.03, h) + 0.22 * k)
    const at = add(panel.middle, add(scale(panel.normal, lift), [0, 0, panel.width * 0.05 * k]))
    const [x, y, away] = spot(lens, aspect, at)
    // never through the camera: whoever goes past a screen leaves it at the edge of the window
    const safe = Math.max(away, 0.25)
    return [away > 0.25 ? clamp(x, -1.5, 2.5) : 0.5, away > 0.25 ? clamp(y, -2, 3) : 0.5, Math.log(safe), Math.log(Math.max(panel.width / (lens.span * safe), 1e-3))]
  }
}

/** The turn that lays a sheet on a screen: its right is the screen's right, its back is the glass. */
export function facing(panel: Panel): Turn {
  const right = unit(sub(panel.corners[1] as Vec3, panel.corners[0] as Vec3))
  const out = panel.normal
  return basis(right, cross(out, right), out)
}

/** Upright and with the picture's side towards the camera, as if it lay on a screen right in front of us. */
export const upright: Turn = basis([1, 0, 0], [0, 0, 1], [0, -1, 0])

/** In the air: the nose along the path, seen half from above, the wings banked. The world's y points into the window. */
function flying(side: number, fly: number, air: Air): Turn {
  const swing = Math.sin(fly * Math.PI)
  const heading = side * air.way * mix(62, 112, fly) // clockwise from straight up
  const bank = side * air.way * (22 + 14 * Math.sin(fly * 5 + air.time * 0.7))
  return times(times(upright, about(0, 0, 1, -heading)), times(about(0, 1, 0, bank), about(1, 0, 0, -26 - 10 * swing)))
}
