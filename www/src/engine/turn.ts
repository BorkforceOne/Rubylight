/** Turns in space, as unit quaternions. */

import { type Vec3, add, cross, scale } from './math.ts'

export type Turn = readonly [number, number, number, number]

/** First `b`, then `a`. */
export const times = (a: Turn, b: Turn): Turn => [
  a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
  a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
  a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
  a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
]

/** Around an axis, in degrees. */
export const about = (x: number, y: number, z: number, angle: number): Turn => {
  const s = Math.sin((angle * Math.PI) / 360)
  return [x * s, y * s, z * s, Math.cos((angle * Math.PI) / 360)]
}

export const turned = (q: Turn, v: Vec3): Vec3 => {
  const u: Vec3 = [q[0], q[1], q[2]]
  const t = scale(cross(u, v), 2)
  return add(add(v, scale(t, q[3])), cross(u, t))
}

/** From one to the other the short way round. */
export function between(a: Turn, b: Turn, k: number): Turn {
  let c = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
  const s = c < 0 ? -1 : 1
  c = Math.min(1, Math.abs(c))
  const angle = Math.acos(c)
  const [p, q] = angle < 1e-3 ? [1 - k, k * s] : [Math.sin((1 - k) * angle) / Math.sin(angle), (Math.sin(k * angle) / Math.sin(angle)) * s]
  return [a[0] * p + b[0] * q, a[1] * p + b[1] * q, a[2] * p + b[2] * q, a[3] * p + b[3] * q]
}

/** The turn that brings x, y and z to three given directions. */
export function basis(x: Vec3, y: Vec3, z: Vec3): Turn {
  const trace = x[0] + y[1] + z[2]
  if (trace > 0) {
    const s = Math.sqrt(trace + 1) * 2
    return [(y[2] - z[1]) / s, (z[0] - x[2]) / s, (x[1] - y[0]) / s, s / 4]
  }
  if (x[0] > y[1] && x[0] > z[2]) {
    const s = Math.sqrt(1 + x[0] - y[1] - z[2]) * 2
    return [s / 4, (y[0] + x[1]) / s, (z[0] + x[2]) / s, (y[2] - z[1]) / s]
  }
  if (y[1] > z[2]) {
    const s = Math.sqrt(1 + y[1] - x[0] - z[2]) * 2
    return [(y[0] + x[1]) / s, s / 4, (z[1] + y[2]) / s, (z[0] - x[2]) / s]
  }
  const s = Math.sqrt(1 + z[2] - x[0] - y[1]) * 2
  return [(z[0] + x[2]) / s, (z[1] + y[2]) / s, s / 4, (x[1] - y[0]) / s]
}
