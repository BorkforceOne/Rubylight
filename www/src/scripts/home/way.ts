/** Where on the way the visitor is. Every text belongs to a stop of the journey, and between two texts the picture is
 *  under way; further down, the distance scrolled is time in the life of one picture. */

import { end } from '@/engine/trip.ts'
import type { Show } from '@/engine/show.ts'

interface Text {
  stop: number
  words: HTMLElement
  middle: number
}

/** Between -1 and 0 the picture comes out of the train; that takes this share of the window's height. */
const coming = 0.7

export class Way {
  private readonly texts: Text[]
  private readonly tunnel: HTMLElement | null
  private readonly bead: HTMLElement | null
  private readonly steps: { at: number; item: HTMLElement; y: number }[]
  private readonly tall: MediaQueryList
  private readonly show: Show
  private dark = [0, 1]
  private line = 0.5
  private now = 0
  private resting = 0
  /** Which way the visitor scrolls: 1 down, -1 up, 0 before they have; and the place this was last seen at. */
  private way = 0
  private seen = scrollY
  /** The stop the bird lands at, once somebody has paused between two. */
  private landing: number | null = null

  constructor(root: HTMLElement, tall: MediaQueryList, show: Show) {
    this.tall = tall
    this.show = show
    this.texts = [...root.querySelectorAll<HTMLElement>('[data-stop]')].map((section) => ({
      stop: Number(section.dataset['stop']),
      words: section.querySelector<HTMLElement>('[data-words]') ?? section,
      middle: 0,
    }))
    this.tunnel = root.querySelector('[data-tunnel]')
    this.bead = root.querySelector('[data-bead]')
    this.steps = [...root.querySelectorAll<HTMLElement>('[data-line] [data-at]')].map((item) => ({ at: Number(item.dataset['at']), item, y: 0 }))
  }

  /** Measures the page. Needed whenever its layout changes. */
  survey() {
    const high = innerHeight
    const top = (element: HTMLElement) => element.getBoundingClientRect().top + scrollY
    // the line one reads at: the middle of the window, or of the part below the picture
    this.line = this.tall.matches ? 0.56 + 0.44 * 0.42 : 0.5
    for (const text of this.texts) text.middle = top(text.words) + Math.min(text.words.offsetHeight, high * 0.7) / 2
    // the page begins with the first text, wherever its words are
    const first = this.texts[0]
    if (first) first.middle = high * this.line
    if (this.tunnel) this.dark = [top(this.tunnel) - high * 0.9, top(this.tunnel) + this.tunnel.offsetHeight * 0.55 - high * 0.5]
    if (this.bead) this.now = parseFloat(getComputedStyle(this.bead).top) + this.bead.offsetHeight / 2
    for (const step of this.steps) step.y = top(step.item)
    this.follow()
  }

  /** `settled`: nobody has scrolled for a moment. */
  follow(settled = false) {
    const { show, texts } = this
    const moved = scrollY - this.seen
    // a finger that trembles is no change of mind
    const turned = moved * this.way <= 0 && Math.abs(moved) > 12
    if (turned) this.landing = null
    if (turned || moved * this.way > 0) [this.way, this.seen] = [Math.sign(moved), scrollY]
    const at = scrollY + innerHeight * this.line
    let goal = texts.at(-1)?.stop ?? 0
    for (let i = 0; i < texts.length - 1; i++) {
      const [a, b] = [texts[i], texts[i + 1]] as [Text, Text]
      if (at >= b.middle) continue
      // around each text the picture stays with it
      const k = Math.min(1, Math.max(0, ((at - a.middle) / (b.middle - a.middle) - 0.28) / 0.44))
      const under = k > 0 && k < 1
      // whoever pauses between two sees the bird land ahead, not hang in the air; small steps in the same direction
      // don't call it back
      if (settled && under) this.landing = (this.way || k - 0.5) > 0 ? b.stop : a.stop
      if (!under || (this.landing !== a.stop && this.landing !== b.stop)) this.landing = null
      goal = this.landing ?? a.stop + (b.stop - a.stop) * k
      break
    }
    show.journey.goal = goal
    show.riding = goal === texts.at(-1)?.stop
    const [from, to] = this.dark as [number, number]
    show.tunnel = Math.min(1, Math.max(0, (scrollY - from) / Math.max(1, to - from)))
    show.trip.goal = this.time()
    show.wake()
    clearTimeout(this.resting)
    if (!settled) this.resting = window.setTimeout(() => this.follow(true), 420)
  }

  /** The time in the life of the one picture, or null far above it. */
  private time(): number | null {
    const y = scrollY + this.now
    const first = this.steps[0]
    if (!first) return null
    if (y < first.y) {
      const t = (y - first.y) / (innerHeight * coming)
      return t > -1 ? t : null
    }
    for (let i = 0; i < this.steps.length - 1; i++) {
      const [a, b] = [this.steps[i], this.steps[i + 1]] as [typeof first, typeof first]
      if (y < b.y) return a.at + ((y - a.y) / (b.y - a.y)) * (b.at - a.at)
    }
    const last = this.steps.at(-1) ?? first
    return Math.min(end, last.at + (y - last.y) / 140)
  }
}
