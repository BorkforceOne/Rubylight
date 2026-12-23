/** The 16:9 picture that folds into the Nightjar. The fold is rigid: no panel ever stretches, so a real sheet of paper
 *  does the same. The sheet is 16 wide and 9 high; x runs from the centre fold, y down, z towards the viewer. */

import { type Vec3, add, clamp, cross, dot, length, scale, sub, unit } from './math.ts'

export interface Panel {
  at: Vec3[]
  /** The place in the picture, from its upper left. */
  uv: [number, number][]
}

type Name = 'body' | 'front' | 'wing' | 'tail'
type Triangle = [Vec3, Vec3, Vec3]

const along = (a: Vec3, b: Vec3, k: number) => add(a, scale(b, k))

/** Turns p about the line a-b, to the viewer's side. */
function turn(p: Vec3, a: Vec3, b: Vec3, angle: number): Vec3 {
  const k = unit(sub(b, a))
  const v = sub(p, a)
  const side = cross(k, v)
  const way = scale(k, dot(k, v) * (1 - Math.cos(angle)))
  const to = (s: number) => add(along(add(a, scale(v, Math.cos(angle))), side, Math.sin(angle) * s), way)
  const q = to(1)
  return q[2] < 0 ? to(-1) : q
}

const diagonal = Math.hypot(8, 9)
const inner = (17 - diagonal) / 2
const beak: Vec3 = [0, 0, 0]
const end: Vec3 = [0, 9, 0]
const tip: Vec3 = [8, 0, 0]
const corner: Vec3 = [8, 9, 0]
const joint: Vec3 = [inner, inner, 0]
const knee: Vec3 = along(tip, sub(end, tip), ((17 + diagonal) / 2 - 9) / diagonal)
const reach = length(sub(knee, tip))
const flat: Record<Name, Triangle> = { body: [beak, end, joint], front: [beak, joint, tip], wing: [tip, joint, knee], tail: [end, joint, knee] }
const names = Object.keys(flat) as Name[]

/** Where the wing's tip and its knee are while the ear closes. The joint has one degree of freedom, solved directly. */
function ear(angle: number): [Vec3, Vec3] {
  if (angle < 1e-4) return [tip, knee]
  const now = turn(tip, beak, joint, angle)
  const k = unit(sub(joint, end))
  const centre = along(end, k, dot(sub(knee, end), k))
  const u = sub(knee, centre)
  let v = cross(k, u)
  if (v[2] < 0) v = scale(v, -1)
  const w = sub(now, centre)
  const [a, b] = [dot(u, w), dot(v, w)]
  const t = Math.atan2(b, a) + Math.acos(clamp((dot(u, u) + dot(w, w) - reach * reach) / 2 / Math.hypot(a, b), -1, 1))
  return [now, along(along(centre, u, Math.cos(t)), v, Math.sin(t))]
}

const mirror = (p: Vec3): Vec3 => {
  const k = unit(sub(end, tip))
  const v = sub(p, tip)
  return along(along(tip, k, 2 * dot(k, v)), v, -1)
}
const edge = (a: Vec3, b: Vec3, p: Vec3) => (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])

/** The part of a flat shape that lies on one panel. */
function within(shape: Vec3[], panel: Triangle): Vec3[] | null {
  const middle = scale(add(add(panel[0], panel[1]), panel[2]), 1 / 3)
  for (let i = 0; i < 3; i++) {
    const [a, b] = [panel[i as 0], panel[((i + 1) % 3) as 0]]
    const s = Math.sign(edge(a, b, middle))
    const out: Vec3[] = []
    shape.forEach((p, n) => {
      const q = shape[(n + 1) % shape.length] as Vec3
      const [dp, dq] = [edge(a, b, p) * s, edge(a, b, q) * s]
      if (dp >= -1e-9) out.push(p)
      if ((dp > 1e-9 && dq < -1e-9) || (dp < -1e-9 && dq > 1e-9)) out.push(along(p, sub(q, p), dp / (dp - dq)))
    })
    shape = out
    if (shape.length < 3) return null
  }
  return shape
}
/** The lower corner once it has closed, cut where the later folds run. */
const flaps = names.map((name) => [name, within([tip, mirror(corner), end], flat[name])] as const).filter((f): f is [Name, Vec3[]] => !!f[1])

/** Carries a point of a flat panel to where the panel is now. */
function onto(from: Triangle, to: Triangle) {
  const [e, f] = [sub(from[1], from[0]), sub(from[2], from[0])]
  const area = e[0] * f[1] - e[1] * f[0]
  const [d, g] = [sub(to[1], to[0]), sub(to[2], to[0])]
  const n = scale(unit(cross(d, g)), Math.sign(area))
  return (p: Vec3, lift: number) => {
    const v = sub(p, from[0])
    return along(along(along(to[0], d, (v[0] * f[1] - v[1] * f[0]) / area), g, (e[0] * v[1] - e[1] * v[0]) / area), n, lift)
  }
}

/** Every panel of the sheet. All angles in radians; `fold(0, 0, 0)` is the flat picture.
 *  corners 0 to 180 degrees: the two lower corners close over the picture, first and alone.
 *  ridge 0 to 90 degrees: the centre fold comes forward.
 *  ears 0 to 180 degrees: both wings; the other folds follow from this one angle. */
export function fold(corners: number, ridge: number, ears: number): Panel[] {
  const [t, k] = ear(ears)
  const now: Record<Name, Triangle> = { body: [beak, end, joint], front: [beak, joint, t], wing: [t, joint, k], tail: [end, joint, k] }
  const half: { at: Vec3[]; from: Vec3[] }[] = names.map((name) => ({ at: now[name], from: flat[name] }))
  if (corners < Math.PI - 1e-3) half.push({ at: [tip, turn(corner, tip, end, corners), end], from: [tip, corner, end] })
  else {
    for (const [name, part] of flaps) {
      const put = onto(flat[name], now[name])
      half.push({ at: part.map((q) => put(q, 0.02)), from: part.map(mirror) })
    }
  }
  const [c, s] = [Math.cos(ridge), Math.sin(ridge)]
  return [1, -1].flatMap((side) =>
    half.map(({ at, from }) => ({
      at: at.map(([x, y, z]): Vec3 => [side * (x * c + z * s), y, z * c - x * s]),
      uv: from.map(([x, y]): [number, number] => [(side * x + 8) / 16, y / 9]),
    })),
  )
}
