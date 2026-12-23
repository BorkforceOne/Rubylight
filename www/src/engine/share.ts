/** How sharp the pictures are drawn, as a share of what the window could show, and when its pixels change their size. */

/** A graphics chip that can't keep up gets fewer pixels, step by step. A picture always waits for the screen's next beat, so
 *  one step may change nothing where two do. If two don't make the pictures come any faster either, both are taken back and
 *  nothing more is tried: a phone that saves power shows 30 a second on purpose. */
export class Share {
  now = 1
  private readonly least: number
  /** Seconds from one picture to the next, of late. */
  private usual = 1 / 60
  private slow = 0
  /** How things were before the steps that have brought nothing so far. */
  private before: { share: number; usual: number; steps: number } | null = null
  /** What came of the last try when it was in vain. Only a chip that gets much slower than that has another one. */
  private vain = 0

  constructor(least: number) {
    this.least = least
  }

  /** Another picture came after so many seconds. Answers whether the share has changed. */
  took(seconds: number): boolean {
    if (seconds >= 0.2) return false // the page was away
    this.usual += (seconds - this.usual) * 0.05
    this.slow = seconds > 1 / 42 ? this.slow + 1 : Math.max(0, this.slow - 0.5)
    if (this.slow <= 45 || this.usual < this.vain * 1.4) return false
    this.slow = -60
    const { usual } = this
    if (this.before && usual <= this.before.usual * 0.9) this.before = null
    if (this.before && (this.before.steps === 2 || this.now <= this.least)) {
      this.now = this.before.share
      this.before = null
      this.vain = usual
      return true
    }
    if (this.now <= this.least) return false
    this.vain = 0
    this.before ??= { share: this.now, usual, steps: 0 }
    this.before.steps++
    this.now = Math.max(this.least, this.now * 0.78)
    return true
  }
}

/** Calls back whenever the window's pixels get finer or coarser: the page was zoomed, or moved to another monitor. */
export function onDensity(then: () => void, signal?: AbortSignal) {
  if (signal?.aborted) return
  matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener('change', () => {
    onDensity(then, signal)
    then()
  }, { once: true, ...(signal && { signal }) })
}
