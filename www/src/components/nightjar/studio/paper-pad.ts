/** The paper controller on /nightjar/: fingers, a mouse and the keyboard push its parts, springs bring them back.
 *  It behaves like a real one with some years behind it: its sticks stand a little crooked and don't reach the rim
 *  everywhere, so that there is something to see and to correct. */

import { clamp, type Point } from '@/lib/pad.ts'

export interface Reading {
  /** Left stick, then right stick, -1 to 1. */
  axes: number[]
  /** In the browser's standard order, 0 to 1. */
  buttons: number[]
}

interface Hold {
  part: string
  from: Point
  to: Point
  /** When it was taken hold of, in milliseconds. */
  at: number
  moved: boolean
}

const parts = 17
/** How far a finger moves a stick from its middle to the rim, in the drawing's units. */
const way = 46
const rest: readonly Point[] = [[0.031, -0.022], [-0.026, 0.03]]
const sticks = [
  { up: 'KeyW', down: 'KeyS', left: 'KeyA', right: 'KeyD' },
  { up: 'KeyI', down: 'KeyK', left: 'KeyJ', right: 'KeyL' },
]
/** Which key presses which button. */
const keys: Record<string, number> = {
  Digit1: 0, Digit2: 1, Digit3: 2, Digit4: 3, KeyE: 4, KeyU: 5, KeyQ: 6, KeyO: 7, KeyV: 8, KeyN: 9, KeyF: 10, KeyH: 11,
  ArrowUp: 12, ArrowDown: 13, ArrowLeft: 14, ArrowRight: 15, KeyB: 16,
}
const known = new Set([...Object.keys(keys), ...sticks.flatMap((stick) => Object.values(stick))])

/** What it plays by itself when it first comes into view. */
function example(t: number): Reading | undefined {
  if (t > 3.5) return undefined
  const reading: Reading = { axes: [0, 0, 0, 0], buttons: Array<number>(parts).fill(0) }
  const turn = clamp((t - 0.2) / 2.1)
  if (turn > 0 && turn < 1) {
    const angle = -2.4 + turn * 2 * Math.PI * 1.15
    const tilt = Math.min(1, turn * 5)
    reading.axes[0] = Math.cos(angle) * tilt
    reading.axes[1] = Math.sin(angle) * tilt
  }
  if (t > 1.5 && t < 2.9) reading.axes[2] = -0.55 * Math.sin(((t - 1.5) / 1.4) * Math.PI)
  if (t > 1.9 && t < 3.1) reading.buttons[7] = Math.sin(((t - 1.9) / 1.2) * Math.PI)
  if (t > 2.6 && t < 2.95) reading.buttons[0] = 1
  return reading
}

export class PaperPad {
  readonly now: Reading = { axes: rest.flat(), buttons: Array<number>(parts).fill(0) }
  readonly #holds = new Map<number, Hold>()
  readonly #keys = new Set<string>()
  readonly #clicks = new Map<number, number>()
  #example: number | undefined

  /** Someone takes hold of a part. `id` is the finger. */
  take(id: number, part: string, at: Point, time: number) {
    this.#example = undefined
    this.#holds.set(id, { part, from: at, to: at, at: time, moved: false })
  }

  move(id: number, at: Point) {
    const hold = this.#holds.get(id)
    if (!hold) return
    hold.to = at
    if (Math.hypot(at[0] - hold.from[0], at[1] - hold.from[1]) > 5) hold.moved = true
  }

  drop(id: number, time: number) {
    const hold = this.#holds.get(id)
    this.#holds.delete(id)
    // A tap on a stick presses it down, as a thumb would.
    if (hold?.part.startsWith('stick') && !hold.moved && time - hold.at < 400) this.#clicks.set(hold.part.endsWith('0') ? 10 : 11, time + 160)
  }

  /** True when the key belongs to the controller. */
  key(code: string, down: boolean): boolean {
    const ours = known.has(code)
    if (!ours && !code.startsWith('Shift')) return false
    this.#example = undefined
    if (down) this.#keys.add(code)
    else this.#keys.delete(code)
    return ours
  }

  release() {
    this.#keys.clear()
    this.#holds.clear()
  }

  /** Plays a short piece by itself, until someone touches it. */
  show(time: number) {
    this.#example = time
  }

  get showing(): boolean {
    return this.#example !== undefined
  }

  /** Moves every part on by this many milliseconds. */
  step(time: number, passed: number): Reading {
    const played = this.#example === undefined ? undefined : example((time - this.#example) / 1000)
    if (!played) this.#example = undefined
    const wanted = played ?? this.#wanted(time)
    const near = (from: number, to: number, slow: number) => (Math.abs(to - from) < 0.0008 ? to : from + (to - from) * (1 - Math.exp(-passed / slow)))
    for (const which of [0, 1]) {
      const x = wanted.axes[which * 2] ?? 0
      const y = wanted.axes[which * 2 + 1] ?? 0
      const [restX = 0, restY = 0] = rest[which] ?? []
      const worn = 0.952 + 0.026 * Math.sin(3 * Math.atan2(y, x) + 1 + which)
      this.now.axes[which * 2] = near(this.now.axes[which * 2] ?? 0, restX + x * worn, 34)
      this.now.axes[which * 2 + 1] = near(this.now.axes[which * 2 + 1] ?? 0, restY + y * worn, 34)
    }
    for (let i = 0; i < parts; i++) {
      const to = wanted.buttons[i] ?? 0
      const isTrigger = i === 6 || i === 7
      this.now.buttons[i] = isTrigger ? near(this.now.buttons[i] ?? 0, to, played ? 20 : to > (this.now.buttons[i] ?? 0) ? 110 : 45) : to
    }
    return this.now
  }

  #wanted(time: number): Reading {
    const reading: Reading = { axes: [0, 0, 0, 0], buttons: Array<number>(parts).fill(0) }
    const half = this.#keys.has('ShiftLeft') || this.#keys.has('ShiftRight') ? 0.5 : 1
    for (const [which, stick] of sticks.entries()) {
      const x = Number(this.#keys.has(stick.right)) - Number(this.#keys.has(stick.left))
      const y = Number(this.#keys.has(stick.down)) - Number(this.#keys.has(stick.up))
      const length = Math.hypot(x, y) || 1
      reading.axes[which * 2] = (x / length) * half
      reading.axes[which * 2 + 1] = (y / length) * half
    }
    for (const code of this.#keys) {
      const id = keys[code]
      if (id !== undefined) reading.buttons[id] = id === 6 || id === 7 ? half : 1
    }
    for (const hold of this.#holds.values()) {
      const x = hold.to[0] - hold.from[0]
      const y = hold.to[1] - hold.from[1]
      if (hold.part.startsWith('stick')) {
        const which = hold.part.endsWith('0') ? 0 : 1
        const length = Math.max(1, Math.hypot(x, y) / way)
        reading.axes[which * 2] = x / way / length
        reading.axes[which * 2 + 1] = y / way / length
      } else {
        const id = Number(hold.part)
        // A trigger goes all the way in, or as far as the finger moves it.
        reading.buttons[id] = (id === 6 || id === 7) && hold.moved ? clamp(0.5 + y / 80) : 1
      }
    }
    for (const [id, until] of this.#clicks) {
      if (time < until) reading.buttons[id] = 1
      else this.#clicks.delete(id)
    }
    return reading
  }
}
