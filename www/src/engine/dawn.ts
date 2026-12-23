/** The page's last picture: the same house when the morning comes. Nobody plays any more, every screen is off, and one
 *  sees that all of it was white paper from the start. */

import { type Area, beside, fit, hung } from './lens.ts'
import type { Screen, StageFile } from './stage.ts'
import type { Show } from './screens.ts'
import type { Moment } from './world.ts'

export interface Last {
  /** The free part of the window that the house fills. */
  area: Area
  /** Where the moon hangs, as shares of a window with the shape `usual`. */
  moon: readonly [number, number]
  usual: number
}

const off: Show = { play: 0, idle: 0 }
const shows: Record<Screen, Show> = { tv: off, monitor: off, handheld: off, laptop: off, cabin: off, train: off }

/** `aspect` is the window's height divided by its width, `day` goes from 0 (night) to 1. */
export function morning(file: StageFile, { area, moon, usual }: Last, aspect: number, day: number, time: number): Moment {
  const view = file.views.house
  const lens = fit(view, area, aspect)
  return { lens, shows, sheets: [], screens: {}, there: { 'in the morning': 1 }, ride: 0, veil: [0, 1, 0], ruby: 1, turn: 0.35, day, time, moon: hung(lens, aspect, beside(view, area, usual, moon, aspect)) }
}
