/** The bitrates the app's slider stops at: fine steps where a few Mbps matter, coarse ones above. They are those of
 *  client/protocol/desktop-ui/src/stream_overlay_widgets.rs, and tests/nightjar-center.test.ts compares them. */

import type { Lang } from '@/i18n/routes.ts'

/** Up to how many Mbps a part of the slider goes, and how wide its steps are. */
export const parts = [[5, 0.5], [20, 1], [50, 2], [100, 5], [200, 10], [400, 50], [800, 100], [2000, 100]] as const

export const rates: readonly number[] = parts.reduce<number[]>(
  (all, [top, step]) => {
    for (let next = (all.at(-1) ?? 0) + step; next <= top; next += step) all.push(next)
    return all
  },
  [0.5],
)

/** Where the slider stands when the menu opens: 80 Mbps. */
export const first = rates.indexOf(80)

export const rate = (at: number, lang: Lang) => `${(rates[at] ?? 0).toLocaleString(lang, { useGrouping: false })} Mbps`
