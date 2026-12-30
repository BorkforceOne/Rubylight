/** The looks Nightjar comes with, straight from client/plugins: a new one there stands on the page without a change here.
 *  Their pictures are made by client/scripts/plugin.py, by day and by night, with a sample library. */

import type { ImageMetadata } from 'astro'
import type { Lang } from '@/i18n/routes.ts'

type Device = 'phone' | 'tablet' | 'handheld' | 'desktop' | 'tv'

/** What this site reads of a plugin.json; client/plugins/schema.json has all of it. */
interface Recipe {
  id: string
  name: string
  author: string
  /** Who suggested the design, with their permission. */
  idea?: string
  best: Device[]
  summary: string
  description: string
  palettes: { id: string; name: string; night: { accent: string }; day?: object }[]
  texts?: Partial<Record<string, { summary?: string; description?: string; palettes?: Record<string, string> }>>
}

const recipes = import.meta.glob<Recipe>('../../../client/plugins/*/plugin.json', { eager: true, import: 'default' })
const pictures = import.meta.glob<ImageMetadata>('../../../client/plugins/*/shots/*.webp', { eager: true, import: 'default' })

/** The first ones, in the order the app shows them. All others follow by name. */
const first = ['showcase', 'pebble', 'high-score', 'ledger', 'almanac']
const place = ({ id }: Recipe) => (first.includes(id) ? first.indexOf(id) : first.length)

export const looks = Object.values(recipes).sort((a, b) => place(a) - place(b) || a.name.localeCompare(b.name))

/** The words of a look in one language; what nobody has translated stays in English. */
export function said(look: Recipe, lang: Lang) {
  const own = look.texts?.[lang]
  return {
    summary: own?.summary ?? look.summary,
    description: own?.description ?? look.description,
    colors: look.palettes.map(({ id, name, night }) => ({ name: own?.palettes?.[id] ?? name, accent: night.accent })),
  }
}

/** The frame a look stands in: the largest screen it was made for. */
export const frameOf = ({ best }: Recipe) => (['tv', 'handheld', 'desktop'] as const).find((device) => best[0] === device) ?? 'desktop'

/** A picture of a look by night, and by day when it has a light side. */
export function shots({ id, palettes }: Recipe, screen: 'phone' | 'desktop' | 'tv', page: 'home' | 'game') {
  const at = (time: 'night' | 'day') => {
    const picture = pictures[`../../../client/plugins/${id}/shots/${screen}-${time}-${page}.webp`]
    if (!picture) throw new Error(`client/plugins/${id}/shots/${screen}-${time}-${page}.webp is missing. client/scripts/plugin.py shots ${id} makes it.`)
    return picture
  }
  const night = at('night')
  return palettes[0]?.day ? [{ time: 'by-night', image: night }, { time: 'by-day', image: at('day') }] : [{ time: undefined, image: night }]
}
