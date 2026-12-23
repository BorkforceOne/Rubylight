/** What the visitor does at the wheel: with keys, a controller, or a finger held on the picture. */

import type { Controls } from '../engine/drive.ts'
import { clamp } from '../engine/math.ts'

const names: Record<string, string> = { ArrowLeft: 'left', a: 'left', ArrowRight: 'right', d: 'right', ArrowUp: 'gas', w: 'gas', ArrowDown: 'brake', s: 'brake', ' ': 'brake' }
const nameOf = (event: KeyboardEvent) => names[event.key.length === 1 ? event.key.toLowerCase() : event.key]
/** Things on the page that need the arrow keys and the space bar themselves. */
const own = 'input,select,textarea,button,a,summary'

/** The controllers in use when somebody last asked, and the one that was taken up after all others. */
let used: number[] = []
let latest = -1

/** The controller somebody plays with: the one they used last. Only those count whose buttons the browser knows. Some
 *  keyboards pretend to be a controller, and their stick leans to one side for ever. */
export function controller(pads: readonly (Gamepad | null)[] = navigator.getGamepads?.() ?? []): Gamepad | undefined {
  const known = pads.filter((pad) => pad !== null).filter((pad) => pad.connected && pad.mapping === 'standard')
  const busy = known.filter(({ axes, buttons }) => buttons.some((button) => button.pressed) || axes.some((axis) => Math.abs(axis) > 0.3)).map((pad) => pad.index)
  latest = busy.find((index) => !used.includes(index)) ?? latest
  used = busy
  return known.find((pad) => pad.index === latest) ?? known[0]
}

export class Hands {
  private readonly stage: HTMLElement
  private readonly leave: () => void
  private readonly keys = new Set<string>()
  private finger: { from: number; now: number; id: number } | null = null
  private ears: AbortController | null = null

  /** `leave` is called when the visitor lets go with Escape or the controller's B. */
  constructor(stage: HTMLElement, leave: () => void) {
    this.stage = stage
    this.leave = leave
  }

  take() {
    this.ears?.abort()
    this.ears = new AbortController()
    const { signal } = this.ears
    const { stage, keys } = this
    addEventListener('keydown', (event) => {
      if (event.key === 'Escape') return this.leave()
      const name = nameOf(event)
      if (!name || event.ctrlKey || event.metaKey || event.altKey) return
      const at = event.target instanceof Element ? event.target.closest(own) : null
      if (at && (event.key === ' ' || at.matches('input,select,textarea'))) return
      event.preventDefault()
      keys.add(name)
    }, { signal })
    addEventListener('keyup', (event) => keys.delete(nameOf(event) ?? ''), { signal })
    addEventListener('blur', () => keys.clear(), { signal })
    stage.addEventListener('pointerdown', (event) => {
      if (this.finger || (event.target as HTMLElement).closest(own)) return
      this.finger = { from: event.clientX, now: event.clientX, id: event.pointerId }
      stage.setPointerCapture(event.pointerId)
    }, { signal })
    stage.addEventListener('pointermove', (event) => {
      if (this.finger?.id === event.pointerId) this.finger.now = event.clientX
    }, { signal })
    for (const name of ['pointerup', 'pointercancel'] as const) {
      stage.addEventListener(name, (event) => {
        if (this.finger?.id === event.pointerId) this.finger = null
      }, { signal })
    }
  }

  rest() {
    this.ears?.abort()
    this.ears = null
    this.keys.clear()
    this.finger = null
  }

  /** Now. The car rolls by itself, so that a finger or one key is enough. */
  read(): Controls {
    const { keys, finger } = this
    const pad = controller()
    const stick = pad?.axes[0] ?? 0
    const pushed = (i: number) => pad?.buttons[i]?.value ?? 0
    if (pushed(1)) this.leave()
    const steer = (keys.has('right') ? 1 : 0) - (keys.has('left') ? 1 : 0) + (Math.abs(stick) > 0.12 ? stick : 0) + pushed(15) - pushed(14) + (finger ? (finger.now - finger.from) / 90 : 0)
    const brake = Math.max(keys.has('brake') ? 1 : 0, pushed(6))
    const gas = Math.max(keys.has('gas') || finger ? 1 : 0, pushed(7), pushed(0), brake ? 0 : 0.62)
    return { steer: clamp(steer, -1, 1), gas, brake }
  }
}
