/** What happens to one picture. It comes out of the phone on the train and lies down in the PC's monitor; there it folds,
 *  leaves in pieces, comes together again and opens on a handheld. The time here is that of a real, measured picture, in
 *  milliseconds: the page lets it run with the scroll wheel, forwards and backwards, and the game stands still meanwhile. */

import { fly, fold as folds, next, open, ready } from '@/data/one.ts'
import type { Frame } from './black.ts'
import { arrived, corners, ears, facing, folded, ridge, through, upright } from './flight.ts'
import { type Panel, fold } from './fold.ts'
import { type Lens, ray, spot } from './lens.ts'
import { type Vec3, add, clamp, ease, follow, mix, scale, step, sub } from './math.ts'
import type { Panel as Screen } from './screens.ts'
import type { Loose, Lying, Pose } from './sheet.ts'
import { type Turn, about, between, times, turned } from './turn.ts'

/** A screen in the window: its middle, from the lower left, and its share of the window's width. */
type Place = readonly [x: number, y: number, wide: number]

export interface Layout {
  monitor: Place
  handheld: Place
  /** Half the width and height of the ring the pieces fly, in window widths. */
  ring: readonly [number, number]
  /** Where both are when the next picture is taken. */
  last: { monitor: Place; handheld: Place }
}

/** What there is to draw. */
export interface Dark {
  cover: number
  lens: Lens
  frames: Frame[]
  sheets: Pose[]
}

/** The time before the first millisecond, while the picture comes out of the train; it is no measured time. */
export const before = -1
export const end = next + 0.6
const sent = folds
const landed = folds + fly
const opened = landed + open
const degrees = Math.PI / 180
/** The folded sheet is drawn at this share of the size it has when it lies in the monitor. */
const small = 0.6
/** One piece in five more than the picture needs. */
const spares = 3
/** Each piece is under way for this share of the flight; the rest is the row they fly in. */
const alone = 0.54

/** The film with the lost piece, in seconds since it began: the sheet folds, one piece falls while the others nearly stand
 *  still, a spare one takes its place, and the picture opens. */
const film = { sent: 0.95, falls: 2.25, helps: 3.9, landed: 5.3, open: 6.5, over: 8 }
/** How far the flight is when the piece falls. */
const lostAt = 0.54
const flight = through([[film.sent, 0], [film.falls, lostAt], [film.helps, lostAt + 0.08], [film.landed, 1]])
/** The bird's largest panel that one sees from the front. */
const largest = 7

/** The middle of a folded panel, in the sheet's own measure. */
const middle = ({ at }: Panel): Vec3 => scale(at.reduce(add), 1 / at.length)

export class Trip {
  /** The time the page asks for; null outside this part. */
  goal: number | null = null
  now = before
  layout: Layout
  private pace = 0
  /** The film with the lost piece, in seconds since it began. */
  private film: number | null = null
  private readonly order: number[]
  private readonly lost: number

  constructor(layout: Layout) {
    this.layout = layout
    // the beak goes first, the tail last, left and right in turn
    const bird = fold(Math.PI, 85 * degrees, 84 * degrees)
    const row = bird.map((panel, i) => ({ i, y: middle(panel)[1] + (i >= bird.length / 2 ? 0.01 : 0) })).sort((a, b) => a.y - b.y)
    this.order = bird.map((_, i) => row.findIndex((r) => r.i === i))
    this.lost = largest
  }

  /** Whether this part shows anything at all. */
  get active(): boolean {
    return this.now > before + 1e-3
  }
  /** Whether it hides everything else. */
  get alone(): boolean {
    return this.now > -0.3
  }
  /** How fast the game's own time runs. */
  get flow(): number {
    return this.now >= next ? step(next, end, this.now) : 1 - step(-0.97, -0.75, this.now)
  }
  get filming(): boolean {
    return this.film !== null
  }
  /** What happens in the film just now. */
  get tells(): 'lost' | 'helped' | 'whole' | null {
    const s = this.film ?? 0
    return s < film.falls + 0.15 ? null : s < film.helps ? 'lost' : s < film.landed + 0.3 ? 'helped' : 'whole'
  }

  /** Shows the way of a picture that loses a piece. */
  play() {
    this.film = 0
  }

  /** Straight to the closest state, without anything in between. */
  cut() {
    const goal = this.goal ?? before
    this.film = null
    this.pace = 0
    this.now = goal < -0.5 ? before : goal < folds / 2 ? 0 : goal < sent + 0.2 ? sent : goal < landed ? sent + fly / 2 : goal < next - 1 ? ready : end
  }

  /** Goes on in time; answers whether anything still moves. */
  step(dt: number): boolean {
    const goal = this.goal ?? before
    if (this.film !== null) {
      this.film += dt
      const s = this.film
      this.now = s < film.sent ? folds * ease(s / film.sent) : s < film.landed ? sent + flight(s) * fly : landed + clamp((s - film.landed) / (film.open - film.landed)) * (ready - landed)
      if (s > film.over || Math.abs(goal - ready) > 9.5) this.film = null
      return true
    }
    const t = this.now
    // how much of a millisecond passes in a real second at most: about the pace of the handover in the house
    const pace = t < 0 ? 1.1 : t < sent ? 5.2 : t < landed ? 1.35 : t < ready ? 2.8 : 14
    // whoever has left this part doesn't wait for it to run back
    const most = this.goal === null ? pace * 6 : pace
    const wish = clamp((goal - t) * 7, -most * 1.25, most)
    this.pace = follow(this.pace, wish, 11, dt)
    const then = t + this.pace * dt
    const there = Math.abs(goal - then) < 2e-3 && Math.abs(this.pace) < 0.05
    this.now = there ? goal : then
    if (there) this.pace = 0
    return !there
  }

  /** `phone`: the screen the picture comes from, and the lens one sees it through. */
  scene(aspect: number, phone: { panel: Screen; lens: Lens } | null): Dark {
    const { layout, now: t } = this
    const lens: Lens = { eye: [0, 0, 0], pitch: 0, span: 0.3 / layout.monitor[2], x: 0, y: 0 }
    const put = (x: number, y: number, share: number, turn: Turn, nearer = 1): Lying => {
      const away = nearer / (share * lens.span)
      return {
        at: scale(ray(lens, aspect, x * 2 - 1, y * 2 - 1), away),
        right: turned(turn, [1, 0, 0]), down: turned(turn, [0, -1, 0]), out: turned(turn, [0, 0, 1]), wide: 1,
      }
    }
    const away = step(next - 2.6, next - 0.4, t)
    const at = (a: Place, b: Place, k: number): Place => [mix(a[0], b[0], k), mix(a[1], b[1], k), Math.exp(mix(Math.log(a[2]), Math.log(b[2]), k))]
    const handheld = at(layout.handheld, layout.last.handheld, away)
    const again = step(next - 0.5, next + 0.1, t)

    const lit = t < 0 ? step(-0.22, 0, t) : clamp(1 - t / (folds * 0.43)) ** 1.4
    const frames: Frame[] = [
      { kind: 'monitor', x: layout.last.monitor[0], y: layout.last.monitor[1], wide: layout.last.monitor[2], seen: step(next - 1.6, next - 0.7, t), lit: again },
      { kind: 'monitor', x: layout.monitor[0], y: layout.monitor[1], wide: layout.monitor[2], seen: step(-0.5, -0.15, t) * (1 - step(sent - 0.5, sent + 0.25, t)), lit },
      { kind: 'handheld', x: handheld[0], y: handheld[1], wide: handheld[2], seen: step(landed - 0.45, landed + 0.2, t), lit: step(landed + open * 0.45, opened, t) },
    ]

    const sheets: Pose[] = []
    const flat = { corners: 0, ridge: 0, ears: 0 }
    if (t < 0) {
      // out of the phone, into the monitor
      const k = ease(clamp((t - before) / 0.92))
      const from = phone ? seen(phone.panel, phone.lens, aspect) : { place: [layout.monitor[0], layout.monitor[1], layout.monitor[2] * 0.72] as Place, turn: upright }
      const [x, y, share] = at(from.place, layout.monitor, k)
      const swing = Math.sin(Math.PI * k)
      const turn = times(between(from.turn, upright, k), times(about(0, 1, 0, -16 * swing), about(1, 0, 0, 9 * swing)))
      sheets.push({ ...put(x, y + 0.035 * swing, share, turn), ...flat })
    } else if (t < sent) sheets.push(this.closing(t / folds, layout.monitor, layout.monitor, folded, put))
    else if (t < landed) sheets.push(this.flying((t - sent) / fly, aspect, put))
    else {
      const h = Math.min(1, arrived + ((1 - arrived) * (t - landed)) / (ready - landed - 0.1))
      const pose = this.closing(h, layout.monitor, handheld, 1, put)
      if (this.film !== null) {
        const white = 1 - step(landed + 0.3, landed + 0.75, t)
        pose.loose = fold(pose.corners, pose.ridge, pose.ears).map((panel, i, all) => ({ ...pose, panel, seen: 1, white: all.length === this.order.length && i === this.lost ? white : 0 }))
      }
      sheets.push(pose)
    }
    if (again > 0) {
      const [x, y, share] = layout.last.monitor
      const pose: Pose = { ...put(x, y, share, upright), ...flat }
      sheets.push({ ...pose, loose: fold(0, 0, 0).map((panel) => ({ ...pose, panel, white: 0, seen: again })) })
    }
    return { cover: step(before + 0.12, -0.36, t), lens, frames, sheets }
  }

  /** The sheet while it folds (`h` runs to `folded`) and while it opens (`h` runs from `arrived` to 1). */
  private closing(k: number, from: Place, to: Place, last: number, put: (x: number, y: number, share: number, turn: Turn) => Lying): Pose {
    const opens = last === 1
    const h = opens ? k : k * folded
    const g = opens ? 1 - (h - arrived) / (1 - arrived) : k
    // it comes a little towards us, then gets small
    const size = shrink(g)
    const place = opens ? to : from
    const stir = lean(g) * (opens ? -0.6 : 1)
    const turn = times(upright, times(about(0, 1, 0, -12 * stir), about(1, 0, 0, 7 * Math.abs(stir))))
    const share = mix(place[2] * size, this.layout.monitor[2] * small, step(0.55, 1, g))
    const home = this.layout.monitor
    const c = step(0.5, 1, g)
    return { ...put(mix(place[0], (home[0] + this.layout.handheld[0]) / 2, c), mix(place[1], (home[1] + this.layout.handheld[1]) / 2, c), share, turn), corners: corners(h) * degrees, ridge: ridge(h) * degrees, ears: ears(h) * degrees }
  }

  /** On the way: every piece flies the same ring, one after the other. */
  private flying(f: number, aspect: number, put: (x: number, y: number, share: number, turn: Turn, nearer?: number) => Lying): Pose {
    const { monitor, handheld, ring } = this.layout
    const [cx, cy] = [(monitor[0] + handheld[0]) / 2, (monitor[1] + handheld[1]) / 2]
    const share = monitor[2] * small
    const beat = Math.sin(f * Math.PI * 6) * step(0, 0.1, f) * (1 - step(0.9, 1, f))
    const [c, r, e] = [Math.PI, 85 * degrees, (84 + 14 * beat) * degrees]
    const panels = fold(c, r, e)
    const count = panels.length + spares
    const way = (n: number, at = f) => clamp((at - ((1 - alone) * n) / (count - 1)) / alone)
    /** Where on the ring something is, as seen from its middle, in window widths. */
    const spot = (k: number): [number, number, number] => {
      const out = Math.sin(Math.PI * clamp(k)) ** 0.62
      const angle = (0.30 - 1.12 * k) * 2 * Math.PI
      return [Math.cos(angle) * ring[0] * out, Math.sin(angle) * ring[1] * out, 1 + 0.3 * Math.sin(angle) * out]
    }
    const lying = (k: number, fall = 0): Lying & { turn: Turn } => {
      const [x, y, far] = spot(k)
      const [a, b] = [spot(k - 0.01), spot(k + 0.01)]
      const heading = (Math.atan2(b[0] - a[0], b[1] - a[1]) * 180) / Math.PI
      const free = step(0, 0.2, k) * (1 - step(0.8, 1, k))
      const turn = between(upright, times(times(upright, about(0, 0, 1, -heading)), times(about(0, 1, 0, 24), about(1, 0, 0, -34))), free)
      return { ...put(cx + x, cy + y / aspect - fall / aspect, share, turn, far), turn }
    }
    const s = this.film ?? 0
    // while one falls, and until another one has taken its place, the others stay in the dark
    const others = 1 - 0.72 * step(film.falls - 0.25, film.falls + 0.15, s) * (1 - step(film.landed - 0.5, film.landed, s))
    const loose = (panel: Panel, n: number, i: number): Loose => {
      const falls = s > film.falls && i === this.lost
      const drops = falls ? clamp((s - film.falls) / 1.6) : 0
      const k = falls ? way(n, lostAt) + 0.05 * drops : way(n)
      const { turn, ...lies } = lying(k, 0.36 * drops * drops)
      // every piece turns once about its own middle
      const spin = 360 * step(0.04, 0.96, k) + 260 * drops
      const own = times(turn, about(i % 2 ? 0.5 : -0.5, 0.8, 0.33, spin))
      const centre = scale(sub(middle(panel), [0, 4.5, 0]), 1 / 16)
      const inWorld = (q: Turn) => turned(q, [centre[0], -centre[1], centre[2]])
      return {
        panel, wide: 1, white: 0, seen: i === this.lost ? 1 - step(0.7, 1, drops) : others,
        at: add(lies.at, sub(inWorld(turn), inWorld(own))),
        right: turned(own, [1, 0, 0]), down: turned(own, [0, -1, 0]), out: turned(own, [0, 0, 1]),
      }
    }
    const pieces = panels.map((panel, i) => loose(panel, this.order[i] as number, i))
    for (let j = 0; j < spares; j++) {
      const n = panels.length + j
      const k = way(n)
      const helps = this.film !== null && j === 0
      const shape = panels[helps ? this.lost : (j * 5 + 1) % panels.length] as Panel
      const piece = loose(shape, n, -1 - j)
      pieces.push({ ...piece, white: 1, seen: step(0.03, 0.14, k) * (helps ? 1 : others * (1 - step(0.84, 0.97, k))) })
    }
    // a piece that is lost is gone for good
    const gone = s > film.falls + 1.6
    const base = lying(clamp(f))
    return { ...base, corners: c, ridge: r, ears: e, loose: gone ? pieces.filter((_, i) => i !== this.lost) : pieces }
  }
}

const shrink = through([[0, 1], [0.14, 1.035], [0.42, 0.97], [1, small]])
const lean = through([[0, 0], [0.28, 1], [0.75, 1.3], [1, 0]])

/** Where a screen of the paper world is in the window, and how it lies there for a camera that looks straight ahead. */
function seen(panel: Screen, lens: Lens, aspect: number): { place: Place; turn: Turn } {
  const [x, y, away] = spot(lens, aspect, panel.middle)
  return { place: [x, y, panel.width / (lens.span * away)], turn: times(about(1, 0, 0, -lens.pitch), facing(panel)) }
}
