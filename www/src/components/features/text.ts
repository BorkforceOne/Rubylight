/** The words of /features/ around the list itself, which is data/features.ts. */

import type { System, Where } from '@/data/features.ts'
import type { Text } from '@/data/text.ts'
import type { Lang } from '@/i18n/routes.ts'

export const words = {
  tab: { en: 'All features of Rubylight and Nightjar', de: 'Alle Funktionen von Rubylight und Nightjar' },
  description: {
    en: 'Everything Rubylight and Nightjar can do: up to 8K and HDR, surround sound, controllers, one library for your launchers, clips, co-op and play away from home.',
    de: 'Alles, was Rubylight und Nightjar können: bis zu 8K und HDR, Surround-Ton, Controller, eine Bibliothek für deine Launcher, Clips, Koop und Spielen unterwegs.',
  },
  card: {
    en: 'Nine little rooms folded from paper: a shelf with a game in it, a controller, a house in a suitcase, a PC that sits up in bed.',
    de: 'Neun kleine Zimmer aus gefaltetem Papier: ein Regal mit einem Spiel, ein Controller, ein Haus im Koffer, ein PC, der sich im Bett aufsetzt.',
  },
  title: { en: 'Everything it can do.', de: 'Alles, was es kann.' },
  lead: {
    en: '{n} features in Rubylight and Nightjar, from picture and sound to friends and files. Each one leads to its guide.',
    de: '{n} Funktionen von Rubylight und Nightjar, von Bild und Ton bis zu Freunden und Dateien. Jede führt zu ihrer Anleitung (Englisch).',
  },
  find: { en: 'Find a feature', de: 'Funktion suchen' },
  hint: { en: 'HDR, clips, Steam …', de: 'HDR, Clips, Steam …' },
  device: { en: 'I play', de: 'Ich spiele' },
  everywhere: { en: 'on any device', de: 'auf jedem Gerät' },
  fresh: { en: 'New in {version}', de: 'Neu in {version}' },
  count: { en: '{n} of {all} features', de: '{n} von {all} Funktionen' },
  none: { en: 'No feature matches that.', de: 'Dazu passt keine Funktion.' },
  all: { en: 'Show all', de: 'Alle zeigen' },
  whole: { en: 'All {n} features', de: 'Alle {n} Funktionen' },
  areas: { en: 'Areas', de: 'Bereiche' },
  end: { en: 'Ready when you are.', de: 'Es kann losgehen.' },
  endLead: {
    en: 'Install Rubylight on the PC with your games, then Nightjar on the device you want to play on.',
    de: 'Installiere Rubylight auf dem PC mit deinen Spielen und danach Nightjar auf dem Gerät, auf dem du spielen willst.',
  },
} satisfies Record<string, Text>

/** Where one plays, as the filter says it. */
export const choices: Record<System | 'moonlight', Text> = {
  android: { en: 'on Android or Android TV', de: 'auf Android oder Android TV' },
  ios: { en: 'on an iPhone or iPad', de: 'auf iPhone oder iPad' },
  windows: { en: 'on another Windows PC', de: 'auf einem anderen Windows-PC' },
  mac: { en: 'on a Mac', de: 'auf einem Mac' },
  linux: { en: 'on a Steam Deck or Linux', de: 'auf Steam Deck oder Linux' },
  appletv: { en: 'on an Apple TV', de: 'auf dem Apple TV' },
  lg: { en: 'on an LG TV', de: 'auf einem LG-Fernseher' },
  browser: { en: 'in a browser', de: 'im Browser' },
  moonlight: { en: 'with Moonlight', de: 'mit Moonlight' },
}

/** Where a feature runs, in a few words. */
export function where(on: Where, lang: Lang): string {
  const say = (en: string, de: string) => (lang === 'en' ? en : de)
  if (on === 'any') return say('Rubylight, with any app', 'Rubylight, mit jeder App')
  if (on === 'apps') return say('Nightjar and Moonlight', 'Nightjar und Moonlight')
  if (on === 'nightjar') return 'Nightjar'
  const has = (...names: System[]) => names.every((name) => on.includes(name))
  const computers = has('windows', 'mac', 'linux')
  const apps = [
    has('android') && 'Android',
    has('ios') && 'iPhone',
    has('ios') && 'iPad',
    computers ? say('computers', 'Computern') : has('windows') && 'Windows',
    !computers && has('mac') && 'Mac',
    !computers && has('linux') && 'Linux',
    has('appletv') && 'Apple TV',
    has('lg') && say('LG TVs', 'LG-Fernsehern'),
  ].filter((name) => name !== false)
  if (!apps.length) return say('In the browser', 'Im Browser')
  const list = new Intl.ListFormat(say('en-GB', 'de'), { type: 'conjunction' }).format(apps)
  return `Nightjar ${say('on', 'auf')} ${list}${has('browser') ? say(', and in the browser', ' und im Browser') : ''}`
}

/** Whether somebody who plays there has it. */
export function reaches(on: Where, place: System | 'moonlight') {
  if (on === 'any') return true
  if (on === 'apps') return place !== 'browser'
  if (place === 'moonlight') return false
  return on === 'nightjar' ? place !== 'browser' : on.includes(place)
}
