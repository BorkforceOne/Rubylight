/** What Nightjar does with sticks and triggers on their way to the PC, and what a browser can tell about a controller.
 *  The formulas are the app's own: client/protocol/policy/src/controller/deadzone.rs for the sticks and for Android's
 *  triggers, client/protocol/desktop-config/src/gamepad_types.rs for the triggers everywhere else.
 *  Nothing here touches the page, so the studio on /nightjar/ and tests/nightjar-pad.test.ts run the same code. */

export type Point = readonly [x: number, y: number]

/** Android has its own way with dead zones. Windows, Linux, Mac, iPhone, iPad, Apple TV and LG TVs share the other. */
export type App = 'android' | 'other'

/** In percent of the travel, as in the app's settings. */
export interface Zones {
  /** Stick dead zone. On Android it can be negative: then it lifts small movements over a game's own dead zone. */
  inner: number
  /** Stick outer dead zone: how far before its rim the stick counts as fully tilted. */
  outer: number
  trigger: number
}

/** How far each setting goes in the app. */
export const ranges: Record<App, Record<keyof Zones, readonly [least: number, most: number]>> = {
  android: { inner: [-20, 20], outer: [0, 50], trigger: [0, 30] },
  other: { inner: [0, 50], outer: [0, 50], trigger: [0, 30] },
}

/** What a new installation starts with. */
export const initial: Record<App, Zones> = {
  android: { inner: 7, outer: 0, trigger: 2 },
  other: { inner: 0, outer: 0, trigger: 0 },
}

/** Android treats less than this as a stick at rest, whatever the setting says. */
const still = 0.01

export const clamp = (value: number, least = 0, most = 1) => Math.min(most, Math.max(least, value))

const tilted = (x: number, y: number, from: number, to: number): Point => (from === to ? [x, y] : [(x * to) / from, (y * to) / from])

/** The travel between the two dead zones, stretched to the full way. */
function stretched(x: number, y: number, inner: number, limit: number): Point {
  const tilt = Math.hypot(x, y)
  if (tilt <= inner || tilt === 0) return [0, 0]
  return tilted(x, y, tilt, limit <= inner ? 1 : clamp((tilt - inner) / (limit - inner)))
}

/** Where the PC sees a stick that stands at x, y. Both run from -1 to 1. */
export function stick(app: App, x: number, y: number, zones: Pick<Zones, 'inner' | 'outer'>): Point {
  const inner = zones.inner / 100
  const outer = clamp(zones.outer / 100, 0, 0.5)
  const limit = 1 - outer
  if (app === 'other') return inner <= 0 && outer <= 0 ? [x, y] : stretched(x, y, clamp(inner), limit)

  const tilt = Math.hypot(x, y)
  // Outside the dead zone alone, Android passes the stick on as it is.
  if (inner > 0) return outer > 0 ? stretched(x, y, inner, limit) : tilt <= inner ? [0, 0] : [x, y]
  if (tilt <= still) return [0, 0]
  const lift = clamp(-inner)
  if (outer > 0) return tilted(x, y, tilt, clamp(lift + clamp(tilt / limit) * (1 - lift)))
  const raised = lift + tilt * (1 - lift)
  return raised >= 1 || tilt >= 1 ? [x, y] : tilted(x, y, tilt, raised)
}

/** How far the PC sees a stick tilted that is tilted this far, 0 to 1. */
export const response = (app: App, tilt: number, zones: Pick<Zones, 'inner' | 'outer'>) => clamp(Math.abs(stick(app, clamp(tilt), 0, zones)[0]))

/** The corners of the response, for drawing it as one line. Two points above each other are a jump. */
export function corners(app: App, zones: Pick<Zones, 'inner' | 'outer'>): Point[] {
  const inner = zones.inner / 100
  const limit = 1 - clamp(zones.outer / 100, 0, 0.5)
  if (app === 'android' && inner <= 0) {
    const lift = clamp(-inner)
    return [[0, 0], [still, 0], [still, lift + (still / limit) * (1 - lift)], [limit, 1], [1, 1]]
  }
  if (app === 'android' && limit === 1) return [[0, 0], [inner, 0], [inner, inner], [1, 1]]
  if (limit <= inner) return [[0, 0], [inner, 0], [inner, 1], [1, 1]]
  return [[0, 0], [inner, 0], [limit, 1], [1, 1]]
}

/** A trigger's travel, 0 to 1, as the number the PC gets: 0 to 255. */
export function trigger(app: App, travel: number, dead: number): number {
  const pulled = clamp(travel)
  if (app === 'android') return pulled <= dead / 100 ? 0 : Math.trunc(pulled * 255)
  const value = Math.round(pulled * 32767)
  const edge = Math.trunc((dead * 32767) / 100)
  return value <= edge ? 0 : Math.trunc(((value - edge) * 255) / (32767 - edge))
}

/* ---- What the browser says about a controller ---- */

interface PadName {
  /** The controller's name in the browser's own words. */
  name: string
  /** USB number of its maker, when the browser gives it. */
  vendor?: string
}

/** Takes a Gamepad.id apart. Chrome writes 'Name (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)', Firefox '054c-0ce6-Name', Safari a plain name. */
export function nameOf(id: string): PadName {
  const numbered = /^([0-9a-f]{1,4})-[0-9a-f]{1,4}-(.+)$/i.exec(id.trim())
  if (numbered) return { name: (numbered[2] ?? '').trim(), vendor: hex(numbered[1]) }
  const noted = /^(.*?)\s*\(([^()]*(?:STANDARD GAMEPAD|Vendor:)[^()]*)\)$/i.exec(id.trim())
  if (!noted) return { name: id.trim() }
  const vendor = /Vendor:\s*([0-9a-f]{1,4})/i.exec(noted[2] ?? '')?.[1]
  return { name: (noted[1] ?? '').trim(), ...(vendor && { vendor: hex(vendor) }) }
}

const hex = (digits = '') => digits.toLowerCase().padStart(4, '0')

/** What stands on the four round buttons, by family: letters in Xbox order, letters in Nintendo order, or no letters. */
export type Family = 'xbox' | 'nintendo' | 'playstation'

/** The family the browser's name points to. Undefined when it says nothing about it. */
export function familyOf(id: string): Family | undefined {
  const { name, vendor } = nameOf(id)
  if (vendor === '054c' || /dualsense|dualshock|playstation/i.test(name)) return 'playstation'
  if (vendor === '057e' || /nintendo|switch|joy-?con/i.test(name)) return 'nintendo'
  if (vendor === '045e' || /xbox|x-box|xinput/i.test(`${name} ${id}`)) return 'xbox'
  return undefined
}

/* ---- What it learns while you play ---- */

/** How far a stick gets in every direction, learned while it is turned along its rim. */
export class Reach {
  static readonly parts = 72
  readonly far = new Float32Array(Reach.parts)
  #last: { part: number; tilt: number } | undefined

  /** Adds where the stick stands. True when it learned something. */
  add(x: number, y: number): boolean {
    const tilt = Math.hypot(x, y)
    if (tilt < 0.5) {
      this.#last = undefined
      return false
    }
    const part = Math.floor(((Math.atan2(y, x) / (2 * Math.PI) + 1) % 1) * Reach.parts)
    const before = this.#last
    this.#last = { part, tilt }
    let changed = this.#raise(part, tilt)
    if (!before) return changed
    // A quick turn skips directions between two readings: fill them, as long as it was a small step.
    const step = ((part - before.part + Reach.parts * 1.5) % Reach.parts) - Reach.parts / 2
    if (Math.abs(step) > 1 && Math.abs(step) <= 10) {
      for (let i = 1; i < Math.abs(step); i++) {
        const at = (before.part + Math.sign(step) * i + Reach.parts) % Reach.parts
        changed = this.#raise(at, before.tilt + ((tilt - before.tilt) * i) / Math.abs(step)) || changed
      }
    }
    return changed
  }

  #raise(part: number, tilt: number): boolean {
    if (tilt <= (this.far[part] ?? 0) + 0.001) return false
    this.far[part] = tilt
    return true
  }

  /** The share of directions it has seen, 0 to 1. */
  get seen(): number {
    return this.far.reduce((n, tilt) => n + (tilt > 0 ? 1 : 0), 0) / Reach.parts
  }

  /** The shortest way to the rim, once every direction was seen. */
  get least(): number | undefined {
    return this.seen === 1 ? Math.min(...this.far) : undefined
  }

  clear() {
    this.far.fill(0)
    this.#last = undefined
  }
}

/** New readings a second, counted from the time the browser stamps on each of them. Only stretches in which something
 *  moves count: a controller at rest has nothing new to say. */
export class Rate {
  /** Milliseconds of movement one result is made of. */
  static readonly span = 1000
  #before = 0
  #time = 0
  #count = 0
  /** The newest result. */
  perSecond: number | undefined

  /** Adds a reading's time. True when a new result is ready. */
  add(stamp: number): boolean {
    const gap = stamp - this.#before
    if (gap <= 0) return false
    this.#before = stamp
    if (gap > 60) return false
    this.#time += gap
    this.#count += 1
    if (this.#time < Rate.span) return false
    this.perSecond = Math.round((this.#count * 1000) / this.#time)
    this.#time = 0
    this.#count = 0
    return true
  }

  clear() {
    this.#before = this.#time = this.#count = 0
    this.perSecond = undefined
  }
}

/** Where a stick comes to rest when nobody touches it. */
export class Rest {
  #x = 0
  #y = 0
  #since = 0
  /** How far from the middle it stands at rest, 0 to 1. */
  tilt: number | undefined

  /** Adds where the stick stands at this time in milliseconds. True when the result changed. */
  add(x: number, y: number, now: number): boolean {
    const tilt = Math.hypot(x, y)
    if (tilt > 0.3 || Math.hypot(x - this.#x, y - this.#y) > 0.015) {
      this.#x = x
      this.#y = y
      this.#since = now
      return false
    }
    if (now - this.#since < 600 || (this.tilt !== undefined && Math.abs(this.tilt - tilt) < 0.004)) return false
    this.tilt = tilt
    return true
  }

  clear() {
    this.#x = this.#y = this.#since = 0
    this.tilt = undefined
  }
}
