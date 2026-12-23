/** What a browser can tell about the screen it is on, and the bitrate Nightjar would start with there.
 *  The bitrates are the app's own: client/protocol/policy/src/bitrate.rs, and for Android
 *  client/app/src/main/java/com/limelight/preferences/PreferenceResolution.java. */

/** The bitrate in kbps Nightjar starts with, on everything but Android. */
export function startKbps(width: number, height: number, rate: number): number {
  const pace = rate <= 60 ? rate / 60 : Math.sqrt(rate / 60)
  return Math.min(150_000, Math.max(2_000, Math.round(((20_000 * width * height) / (1920 * 1080)) * pace)))
}

const steps = [
  [640 * 360, 1],
  [854 * 480, 2],
  [1280 * 720, 5],
  [1920 * 1080, 10],
  [2560 * 1440, 20],
  [3840 * 2160, 40],
] as const

/** The same on Android, which goes from step to step. */
export function androidStartKbps(width: number, height: number, rate: number): number {
  const pace = (rate <= 60 ? rate : Math.sqrt(rate / 60) * 60) / 30
  const pixels = width * height
  let share: number = steps[steps.length - 1]?.[1] ?? 40
  for (const [i, [most, mbps]] of steps.entries()) {
    if (pixels > most) continue
    const [least, from] = steps[i - 1] ?? [most, mbps]
    share = pixels === most || least === most ? mbps : from + ((pixels - least) / (most - least)) * (mbps - from)
    break
  }
  return Math.round(share * pace) * 1000
}

/** Sizes screens really have. A browser rounds, and a zoomed page changes what it says. */
const sizes = ['1280x720', '1280x800', '1366x768', '1440x900', '1600x900', '1680x1050', '1920x1080', '1920x1200', '2160x1440', '2256x1504', '2560x1080', '2560x1440', '2560x1600', '2880x1800', '2880x1920', '3000x2000', '3024x1964', '3072x1920', '3200x1800', '3200x2000', '3440x1440', '3456x2160', '3456x2234', '3840x1080', '3840x1600', '3840x2160', '3840x2400', '4480x2520', '5120x1440', '5120x2160', '5120x2880', '6016x3384', '7680x2160', '7680x4320'].map((size) => size.split('x').map(Number) as [number, number])
const zooms = [1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 0.9, 0.8, 0.75, 0.67, 0.5]

/** The screen's pixels, longer side first, from what the browser gives: its own units and how many pixels each has. */
export function pixels(width: number, height: number, ratio: number): [number, number] {
  const long = Math.max(width, height) * ratio
  const short = Math.min(width, height) * ratio
  for (const zoom of zooms) {
    const match = sizes.find(([w, h]) => Math.abs(w - long / zoom) <= 3 && Math.abs(h - short / zoom) <= 3)
    if (match) return match
  }
  return [Math.round(long), Math.round(short)]
}

const rates = [24, 25, 30, 48, 50, 60, 72, 75, 90, 100, 120, 144, 160, 165, 170, 175, 180, 200, 240, 280, 300, 360, 390, 480, 500, 540]

/** The refresh rate, from the times between pictures in milliseconds. Undefined when there are too few. */
export function refreshRate(gaps: readonly number[]): number | undefined {
  const good = gaps.filter((gap) => gap > 0 && gap < 60).sort((a, b) => a - b)
  const usual = good[Math.floor(good.length / 2)]
  if (good.length < 20 || !usual) return undefined
  // All of them count together, because some browsers round each one to whole milliseconds. A gap twice as long as usual
  // is a missed picture.
  const pictures = good.reduce((sum, gap) => sum + Math.round(gap / usual), 0)
  const rate = (1000 * pictures) / good.reduce((sum, gap) => sum + gap, 0)
  const near = rates.reduce((best, known) => (Math.abs(known - rate) < Math.abs(best - rate) ? known : best))
  return Math.abs(near - rate) / near < 0.03 ? near : Math.round(rate)
}
