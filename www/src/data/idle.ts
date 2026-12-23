/** Where each screen's idle picture lies on src/assets/idle.webp. tools/shots/convert.mjs makes the sheet, in the same order. */

import type { Screen } from '@/engine/stage.ts'

/** Left, top, right and bottom as parts of the sheet, counted from its top left corner. */
type Cell = readonly [left: number, top: number, right: number, bottom: number]

/** Two columns and three rows of 512 by 256. The edge stays out, or a neighbour shines through where the sheet is drawn small. */
const cell = (column: number, row: number): Cell => {
  const edge = 1.5
  return [(column * 512 + edge) / 1024, (row * 256 + edge) / 768, (column * 512 + 512 - edge) / 1024, (row * 256 + 256 - edge) / 768]
}

/** Nightjar's Home on every screen, and Rubylight's settings page on the PC's monitor. */
export const idle: Record<Screen, Cell> = {
  tv: cell(0, 0),
  monitor: cell(1, 0),
  laptop: cell(0, 1),
  cabin: cell(0, 1),
  handheld: cell(1, 1),
  train: cell(0, 2),
}

/** A desk full of work (tools/shots/work.svg), for the laptop at the kitchen table. */
export const work = cell(1, 2)
