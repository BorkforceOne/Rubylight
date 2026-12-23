/** The stage while there is no live picture: before it has loaded, and for good where it had better not run. Each text has
 *  its still picture, and the nearest text's one stands on the stage. A picture is only loaded when its turn comes. */

import { theme } from '@/lib/theme.ts'

/** As long as in Stills.astro. */
const fade = 500

const light = () => (theme() === 'light' ? 'day' : 'night')

export class Stills {
  private readonly all: HTMLImageElement[]
  private readonly texts: { stop: string; words: HTMLElement }[]
  private readonly stage: HTMLElement
  private readonly tunnel: HTMLElement | null
  private readonly flying: HTMLImageElement | null
  private readonly tall: MediaQueryList
  private readonly listen = () => this.follow()
  private now: HTMLImageElement | null
  private on = false

  constructor(root: HTMLElement, stage: HTMLElement, tall: MediaQueryList) {
    this.stage = stage
    this.tall = tall
    this.all = [...stage.querySelectorAll<HTMLImageElement>('img[data-still]')]
    this.now = this.all.find((img) => img.classList.contains('now') && img.dataset['light'] === light()) ?? null
    this.texts = [...root.querySelectorAll<HTMLElement>('[data-stop]')].map((section) => ({
      stop: section.dataset['stop'] ?? '',
      words: section.querySelector<HTMLElement>('[data-words]') ?? section,
    }))
    this.tunnel = root.querySelector('[data-tunnel]')
    this.flying = stage.querySelector('[data-flying]')
  }

  begin() {
    if (this.on) return
    this.on = true
    addEventListener('scroll', this.listen, { passive: true })
    addEventListener('resize', this.listen)
    this.follow()
  }

  /** The live picture has taken over. */
  end() {
    this.on = false
    removeEventListener('scroll', this.listen)
    removeEventListener('resize', this.listen)
  }

  follow() {
    if (!this.on) return
    // the line one reads at: the middle of the window, or of the part below the picture
    const line = innerHeight * (this.tall.matches ? 0.74 : 0.5)
    this.stage.classList.toggle('dark', !!this.tunnel && this.tunnel.getBoundingClientRect().top < innerHeight * (this.tall.matches ? 0.36 : 0.5))
    let best = { stop: '0', far: Infinity }
    for (const { stop, words } of this.texts) {
      const { top, bottom } = words.getBoundingClientRect()
      const far = Math.abs((top + bottom) / 2 - line)
      if (far < best.far) best = { stop, far }
    }
    // at the top of the page the first picture is right even where the next text already shows
    this.show(scrollY < innerHeight * 0.3 ? '0' : best.stop)
  }

  private show(stop: string) {
    const next = this.all.find((img) => img.dataset['still'] === stop && img.dataset['light'] === light())
    if (!next || next === this.now) return
    this.now = next
    next.loading = 'eager'
    // whoever goes on comes to the dark part
    if (this.flying) this.flying.loading = 'eager'
    void next.decode().catch(() => undefined).then(() => {
      // where a picture didn't come, the last one stays
      if (this.now !== next || !next.naturalWidth) return
      for (const img of this.all) img.classList.toggle('next', img === next)
      next.classList.add('now')
      setTimeout(() => {
        if (this.now === next) for (const img of this.all) img.classList.toggle('now', img === next)
      }, fade)
    })
  }
}
