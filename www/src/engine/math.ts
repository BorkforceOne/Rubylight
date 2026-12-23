/** Small vectors and matrices. The world is Blender's: x to the right, y into the picture, z up, in metres. */

export type Vec3 = readonly [number, number, number]

export const clamp = (v: number, low = 0, high = 1) => Math.min(high, Math.max(low, v))
export const mix = (a: number, b: number, t: number) => a + (b - a) * t
export const step = (a: number, b: number, v: number) => {
  const t = clamp((v - a) / (b - a))
  return t * t * (3 - 2 * t)
}
/** Slow start, slow end, both without a jolt. */
export const ease = (t: number) => t * t * t * (t * (6 * t - 15) + 10)
/** Follows a target at a pace that doesn't depend on the frame rate. */
export const follow = (now: number, target: number, rate: number, dt: number) => target + (now - target) * Math.exp(-rate * dt)

export const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
export const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
export const scale = (a: Vec3, k: number): Vec3 => [a[0] * k, a[1] * k, a[2] * k]
export const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
export const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
export const length = (a: Vec3) => Math.hypot(a[0], a[1], a[2])
export const unit = (a: Vec3): Vec3 => scale(a, 1 / (length(a) || 1))
export const mix3 = (a: Vec3, b: Vec3, t: number): Vec3 => [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)]

/** A point on a cubic curve through a and d, pulled towards b and c. */
export function curve(a: Vec3, b: Vec3, c: Vec3, d: Vec3, t: number): Vec3 {
  const s = 1 - t
  const w = [s * s * s, 3 * s * s * t, 3 * s * t * t, t * t * t] as const
  return [0, 1, 2].map((i) => a[i as 0] * w[0] + b[i as 0] * w[1] + c[i as 0] * w[2] + d[i as 0] * w[3]) as unknown as Vec3
}

/** Column-major product a·b for WebGL. */
export function multiply(a: Float32Array, b: Float32Array): Float32Array {
  const out = new Float32Array(16)
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      let sum = 0
      for (let i = 0; i < 4; i++) sum += (a[i * 4 + r] as number) * (b[c * 4 + i] as number)
      out[c * 4 + r] = sum
    }
  }
  return out
}

/** '#rrggbb' as linear light. */
export function linear(hex: string, power = 1): Vec3 {
  const at = (i: number) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255
    return (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4) * power
  }
  return [at(1), at(3), at(5)]
}

/** A small, repeatable source of chance. */
export function dice(seed: number) {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
