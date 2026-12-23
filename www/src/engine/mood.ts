/** What the light is like: every colour on the stage between night (0) and morning (1). Nobody has a lamp on; by night
 *  there are only the moon, the ruby and whatever the game shows. */

import { type Vec3, clamp, linear, mix3, scale, step } from './math.ts'
import type { Heaven } from './sky.ts'
import type { Light, Room, Screen } from './stage.ts'

/** '#rrggbb' as the window shows it. */
const plain = (hex: string): Vec3 => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as unknown as Vec3

/** How strongly a screen lights its room. A small one does it as if the eye had got used to the dark. */
export const power: Record<Screen, number> = { tv: 14, monitor: 20, handheld: 170, laptop: 26, cabin: 110, train: 240 }

/** The light of a white page. */
export const page: Vec3 = linear('#d3dcff')

const night = {
  moon: linear('#858dcb', 0.46),
  haze: plain('#2b2446'),
  sheets: ['#100d19', '#171325', '#201a34', '#2b2446'].map(plain),
  cut: plain('#4a4168'),
  hole: plain('#ffd7a6'),
}
const day = {
  moon: linear('#d3def8', 0.85),
  haze: plain('#fdeedd'),
  sheets: ['#a9c6e6', '#cfd3ea', '#f3d3d2', '#fdeedd'].map(plain),
  cut: plain('#fff8ec'),
  hole: plain('#fffaf0'),
}

export interface Scene {
  /** 0 night, 1 morning */
  day: number
  /** What each room's screen sends out: a colour of its own, and how much of the game's light. */
  screens: Partial<Record<Room, { own?: Vec3; game?: number }>>
  /** The ruby's light, 1 when at rest. */
  ruby: number
  /** Inside a tunnel there is neither moon nor morning, only what the screen gives. */
  tunnel?: number
  /** The moon in the sky: x, y and radius at a distance of 1. */
  moon: readonly [number, number, number]
}

/** How dark it is on the train, that far into the tunnel. */
export const inside = (tunnel = 0) => step(0.35, 0.95, tunnel)

export function light(rooms: Room[], scene: Scene): Light {
  const t = clamp(scene.day) * (1 - inside(scene.tunnel))
  const screens = new Float32Array(rooms.length * 4)
  // by day the eye has got used to the sun
  const k = 1 - 0.7 * t
  rooms.forEach((room, i) => {
    const { own = [0, 0, 0], game = 0 } = scene.screens[room] ?? {}
    screens.set([...scale(own, k), game * k], i * 4)
  })
  return {
    screens,
    moon: scale(mix3(night.moon, day.moon, t), 1 - 0.94 * inside(scene.tunnel)),
    ruby: scale(linear('#ff2a4c', 1.9), scene.ruby * (1 - 0.6 * t)),
    morning: linear('#fff0dc', 2.4 * step(0.2, 1, t)),
    haze: mix3(night.haze, day.haze, t),
    exposure: 1.1,
  }
}

export function heaven(scene: Scene): Heaven {
  const t = clamp(scene.day)
  const sheets = new Float32Array(12)
  night.sheets.forEach((c, i) => sheets.set(mix3(c, day.sheets[i] as Vec3, t), i * 3))
  return { sheets, cut: mix3(night.cut, day.cut, t), hole: mix3(night.hole, day.hole, t), moon: scene.moon, day: t }
}
