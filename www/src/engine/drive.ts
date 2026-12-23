/** The little racing game's rules: a road that never ends, a few cars to pass, and an autopilot that drives
 *  until somebody takes the wheel. Numbers only; game.ts draws it. */

import { clamp, dice, follow } from './math.ts'

export interface Controls {
  /** -1 left to 1 right */
  steer: number
  /** 0 to 1 */
  gas: number
  brake: number
}

interface Other {
  /** along the road, in metres */
  s: number
  /** across it, 0 in the middle, right is positive */
  x: number
  speed: number
  /** How fast it goes when nobody is in its way. */
  cruise: number
  tint: number
  passed: boolean
}

const lanes = [-3.7, 0, 3.7] as const
/** From the middle to the paint at the edge. */
export const edge = 5.55
const wall = 4.95

/** The road's direction: always within about 50 degrees of the sunset. */
export const heading = (s: number) => 0.5 * Math.sin(s * 0.0029) + 0.27 * Math.sin(s * 0.0077 + 1.3) + 0.085 * Math.sin(s * 0.0171 + 4)
/** How fast it turns, per metre. */
export const bend = (s: number) => 0.00145 * Math.cos(s * 0.0029) + 0.002079 * Math.cos(s * 0.0077 + 1.3) + 0.0014535 * Math.cos(s * 0.0171 + 4)
/** How steeply it climbs. */
export const climb = (s: number) => 0.026 * Math.sin(s * 0.0041 + 0.6) + 0.022 * Math.sin(s * 0.0093 + 2.2)

export class Drive {
  s = 400
  x = 3.7
  speed = 52
  /** Sideways speed. */
  slide = 0
  /** For the eye only: how far the car turns in and leans. */
  yaw = 0
  roll = 0
  shake = 0
  passed = 0
  hits = 0
  readonly others: Other[] = []
  private readonly chance: () => number
  private wish = 2
  private patience = 0

  constructor(seed = 11) {
    this.chance = dice(seed)
    for (let i = 0; i < 6; i++) this.others.push(this.fresh(this.s + 70 + i * 62))
  }

  private fresh(s: number): Other {
    const lane = Math.floor(this.chance() * 3)
    const cruise = 27 + this.chance() * 9
    return { s, x: lanes[lane as 0], speed: cruise, cruise, tint: this.chance(), passed: false }
  }

  /** The next car in a strip of the road, beside this one or ahead: how far it is, in metres, and how fast. */
  private next(x: number, width: number): { gap: number; speed: number } {
    let near = { gap: 160, speed: 90 }
    for (const o of this.others) {
      const gap = o.s - this.s
      if (gap > -9 && gap < near.gap && Math.abs(o.x - x) < width) near = { gap: Math.max(gap, 0), speed: o.speed }
    }
    return near
  }

  private pilot(dt: number): Controls {
    this.patience -= dt
    const free = [0, 1, 2].map((lane) => this.next(lanes[lane as 0], 2.4).gap)
    const room = (lane: number) => free[lane] ?? 0
    if (this.patience <= 0 && room(this.wish) < 74) {
      // the emptiest lane that can be reached, and rather one lane over than two
      const open = [0, 1, 2].filter((lane) => lane === this.wish || (room(lane) > 24 && (Math.abs(lane - this.wish) < 2 || room(1) > 40)))
      const best = open.map((lane) => ({ lane, worth: room(lane) - Math.abs(lane - this.wish) * 18 })).sort((a, b) => b.worth - a.worth)[0]
      if (best && best.lane !== this.wish) {
        this.wish += Math.sign(best.lane - this.wish)
        this.patience = 0.55
      }
    }
    const target = lanes[this.wish as 0] + 0.35 * Math.sin(this.s * 0.011)
    const steer = clamp((target - this.x) * 0.5 - this.slide * 0.23, -1, 1)
    // whoever is in front, in this lane or in the one it is moving to, must not be reached faster than the brake can help
    const tight = [this.next(this.x, 2.3), this.next(lanes[this.wish as 0], 2.3)].some(({ gap, speed }) => gap < 9 + Math.max(0, this.speed - speed) ** 2 / 44)
    return { steer, gas: tight ? 0 : this.speed < 58 ? 1 : 0.62, brake: tight ? 0.9 : 0 }
  }

  /** `hands` is what the visitor does, or null while they only watch. */
  step(dt: number, hands: Controls | null) {
    const c = hands ?? this.pilot(dt)
    const v = this.speed
    this.speed = clamp(v + (c.gas * 17 - c.brake * 34 - 0.0021 * v * v - 1.2) * dt, 6, 88)
    const grip = clamp(v / 24, 0.15, 1)
    const pull = c.steer * 34 * grip
    // the bend pushes outwards; gently, so that it is felt but forgiven
    const push = bend(this.s) * v * v * (hands ? 0.42 : 0.12)
    this.slide = follow(this.slide, 0, 3.6, dt) + (pull - push) * dt
    this.x += this.slide * dt
    if (Math.abs(this.x) > wall) {
      this.x = clamp(this.x, -wall, wall)
      if (Math.abs(this.slide) > 2.5) {
        this.shake = Math.min(1, this.shake + 0.5)
        this.speed *= 0.9
      }
      this.slide *= -0.25
      this.speed = follow(this.speed, 26, 0.7, dt)
      this.shake = Math.max(this.shake, 0.14)
    }
    this.s += this.speed * dt
    this.yaw = follow(this.yaw, clamp(this.slide * 0.032, -0.3, 0.3), 9, dt)
    this.roll = follow(this.roll, clamp(-(pull - push) * 0.0016, -0.075, 0.075), 7, dt)
    this.shake = follow(this.shake, 0, 4.5, dt)
    for (const [i, o] of this.others.entries()) {
      // nobody drives into the car in front, be it another one or this one
      const slow = [this, ...this.others].filter((f) => f !== o && Math.abs(f.x - o.x) < 2.2 && f.s > o.s && f.s - o.s < 11 + Math.max(0, o.speed - f.speed) * 0.6)
      o.speed = follow(o.speed, Math.min(o.cruise, ...slow.map((f) => f.speed)), slow.length ? 5 : 1.2, dt)
      o.s += o.speed * dt
      const gap = o.s - this.s
      if (gap < 0 && !o.passed) {
        o.passed = true
        this.passed++
      }
      if (Math.abs(gap) < 4.4 && Math.abs(o.x - this.x) < 1.9) {
        // a nudge, no wreck
        const behind = gap > 1.5
        this.slide += Math.sign(this.x - o.x || 1) * 7
        if (behind) this.speed = Math.min(this.speed, o.speed * 0.86)
        o.speed = Math.max(o.speed, 30) + (behind ? 7 : 0)
        this.shake = 1
        this.hits++
      }
      if (gap < -45) this.others[i] = this.fresh(Math.max(...this.others.map((other) => other.s), this.s + 170) + 45 + this.chance() * 50)
    }
  }
}
