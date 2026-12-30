/** Every page's address in both languages. The help pages exist in English only. */

export const languages = ['en', 'de'] as const
export type Lang = (typeof languages)[number]

export const routes = {
  home: { en: '/', de: '/de/' },
  features: { en: '/features/', de: '/de/features/' },
  pc: { en: '/pc/', de: '/de/pc/' },
  nightjar: { en: '/nightjar/', de: '/de/nightjar/' },
  plugins: { en: '/nightjar/plugins/', de: '/de/nightjar/plugins/' },
  download: { en: '/download/', de: '/de/download/' },
  works: { en: '/works/', de: '/de/works/' },
  play: { en: '/play/', de: '/de/play/' },
  docs: { en: '/docs/', de: '/docs/' },
  releases: { en: '/releases/', de: '/releases/' },
  credits: { en: '/credits/', de: '/de/credits/' },
  privacy: { en: '/privacy/', de: '/de/datenschutz/' },
  legal: { en: '/legal/', de: '/de/impressum/' },
  missing: { en: '/404/', de: '/404/' },
} as const satisfies Record<string, Record<Lang, string>>

export type Route = keyof typeof routes

/** The address of a page in one language, with an optional anchor. */
export function to(route: Route, lang: Lang, anchor = ''): string {
  return routes[route][lang] + (anchor && `#${anchor}`)
}
