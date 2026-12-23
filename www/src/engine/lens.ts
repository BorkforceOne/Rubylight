/** The camera. It never turns towards things: it stands straight in front of the house like an architect's
 *  camera and moves the lens instead, so upright lines stay upright. A view names a place for the eye and a
 *  box in the world; the lens is chosen so that the box fits into the free part of the window. */

import { type Vec3, clamp, curve, ease, mix, multiply } from './math.ts'

export interface View {
  eye: Vec3
  /** Degrees, 0 looks straight ahead. */
  pitch: number
  /** left, right, bottom, top on the plane `depth` */
  box: readonly [number, number, number, number]
  depth: number
  /** Where a flight leaves this place away from home, and where it leaves towards home. */
  front: Vec3
  back?: Vec3
}

/** left, right, bottom, top as shares of the window */
export type Area = readonly [number, number, number, number]

export interface Lens {
  eye: Vec3
  pitch: number
  /** The picture's width at a distance of 1. */
  span: number
  /** Where the picture's middle looks, at a distance of 1. */
  x: number
  y: number
}

/** `aspect` is the window's height divided by its width. */
export function fit(view: View, area: Area, aspect: number): Lens {
  const [left, right, bottom, top] = view.box
  const a = (view.pitch * Math.PI) / 180
  const flat = [left, right].flatMap((x) =>
    [bottom, top].map((z) => {
      const dx = x - view.eye[0]
      const dy = view.depth - view.eye[1]
      const dz = z - view.eye[2]
      const away = dy * Math.cos(a) + dz * Math.sin(a)
      return [dx / away, (dz * Math.cos(a) - dy * Math.sin(a)) / away] as const
    }),
  )
  const xs = flat.map((p) => p[0])
  const ys = flat.map((p) => p[1])
  const [l, r, b, t] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)]
  const span = Math.max((r - l) / (area[1] - area[0]), (t - b) / (area[3] - area[2]) / aspect)
  return {
    eye: view.eye,
    pitch: view.pitch,
    span,
    x: (l + r) / 2 - ((area[0] + area[1]) / 2 - 0.5) * span,
    y: (b + t) / 2 - ((area[2] + area[3]) / 2 - 0.5) * span * aspect,
  }
}

/** The openings a flight from a to b leaves and arrives through; the same rule as `doors` in scene/views.py. */
export function doors(a: View, b: View): [Vec3, Vec3] {
  const away = b.eye[1] < a.eye[1] - 20
  const home = b.eye[1] > a.eye[1] + 20
  return [home ? (a.back ?? a.front) : a.front, away ? (b.back ?? b.front) : b.front]
}

/** On the way from one lens to the next: out through one door, in through the other. */
export function travel(a: Lens, b: Lens, [out, into]: [Vec3, Vec3], t: number): Lens {
  const k = ease(clamp(t))
  return {
    eye: curve(a.eye, out, into, b.eye, k),
    pitch: mix(a.pitch, b.pitch, k),
    span: Math.exp(mix(Math.log(a.span), Math.log(b.span), k)),
    x: mix(a.x, b.x, k),
    y: mix(a.y, b.y, k),
  }
}

const near = 0.05
const far = 260

/** World to clip space. */
export function matrix(lens: Lens, aspect: number): Float32Array {
  const { eye, span } = lens
  const a = (lens.pitch * Math.PI) / 180
  const c = Math.cos(a)
  const s = Math.sin(a)
  // right (1,0,0), up (0,-s,c), forward (0,c,s)
  const place = new Float32Array([1, 0, 0, 0, 0, -s, -c, 0, 0, c, -s, 0, -eye[0], s * eye[1] - c * eye[2], c * eye[1] + s * eye[2], 1])
  const half = span / 2
  const [l, r, b, t] = [lens.x - half, lens.x + half, lens.y - half * aspect, lens.y + half * aspect]
  const project = new Float32Array([2 / (r - l), 0, 0, 0, 0, 2 / (t - b), 0, 0, (r + l) / (r - l), (t + b) / (t - b), -(far + near) / (far - near), -1, 0, 0, (-2 * far * near) / (far - near), 0])
  return multiply(project, place)
}

/** The direction in the world a point of the window looks in; px and py from -1 to 1, y up. One metre away from the eye's plane. */
export function ray(lens: Lens, aspect: number, px: number, py: number): Vec3 {
  const a = (lens.pitch * Math.PI) / 180
  const u = lens.x + (px * lens.span) / 2
  const v = lens.y + (py * lens.span * aspect) / 2
  return [u, Math.cos(a) - v * Math.sin(a), Math.sin(a) + v * Math.cos(a)]
}

/** Where the moon hangs: x and y as shares of the window, and its radius as a share of the window's width. */
export type Hook = readonly [number, number, number]

/** The moon is hung up beside the house in a window of one shape, `usual`. In every other window it keeps its size and its
 *  distance to the house. */
export function beside(view: View, area: Area, usual: number, [x, y]: readonly [number, number], aspect: number): Hook {
  const there = fit(view, area, usual)
  const here = fit(view, area, aspect)
  const [mx, my] = [there.x + (x - 0.5) * there.span, there.y + (y - 0.5) * there.span * usual]
  return [0.5 + (mx - here.x) / here.span, 0.5 + (my - here.y) / (here.span * aspect), (0.019 * clamp(0.55 / usual, 0.8, 2) * there.span) / here.span]
}

/** The moon's place in the sky: x, y and radius at a distance of 1. */
export function hung(lens: Lens, aspect: number, [x, y, radius]: Hook): [number, number, number] {
  return [lens.x + (x - 0.5) * lens.span, lens.y + Math.tan((lens.pitch * Math.PI) / 180) + (y - 0.5) * lens.span * aspect, radius * lens.span]
}

/** Where a point of the world is in the window: x and y from 0 to 1, from the lower left, and how far away. */
export function spot(lens: Lens, aspect: number, p: Vec3): [number, number, number] {
  const a = (lens.pitch * Math.PI) / 180
  const [dx, dy, dz] = [p[0] - lens.eye[0], p[1] - lens.eye[1], p[2] - lens.eye[2]]
  const away = dy * Math.cos(a) + dz * Math.sin(a)
  return [(dx / away - lens.x) / lens.span + 0.5, ((dz * Math.cos(a) - dy * Math.sin(a)) / away - lens.y) / (lens.span * aspect) + 0.5, away]
}
