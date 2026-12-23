/** The apps' real screens for this site. Made by tools/shots, never drawn by hand; the library in them is a sample. */

import type { ImageMetadata } from 'astro'
import type { Lang } from '@/i18n/routes.ts'
import type { Text } from './text.ts'

interface Shot {
  /** What is on it, for people who can't see it. */
  alt: Text
  /** By language, then by time of day. Day may be missing where the app only has a night look, as on TVs. */
  files: Record<Lang, { night: ImageMetadata; day?: ImageMetadata }>
}

const pictures = import.meta.glob<ImageMetadata>('../assets/shots/*.webp', { eager: true, import: 'default' })

function files(id: string, lang: Lang): Shot['files'][Lang] {
  const night = pictures[`../assets/shots/${id}-${lang}-night.webp`]
  const day = pictures[`../assets/shots/${id}-${lang}-day.webp`]
  if (!night) throw new Error(`src/assets/shots/${id}-${lang}-night.webp is missing. tools/shots/README.md says how to make it.`)
  return day ? { night, day } : { night }
}

/** What each picture shows. Its name starts with the device. */
const alts: Record<string, Text> = {
  'phone-home': {
    en: 'Nightjar on a phone: the last game, Racing Game, fills the upper half of Home with a Resume button. The recently played games are below.',
    de: 'Nightjar auf dem Handy: Das letzte Spiel, Racing Game, füllt die obere Hälfte der Startseite, mit dem Knopf „Fortsetzen“. Darunter stehen die zuletzt gespielten Spiele.',
  },
  'handheld-center': {
    en: 'The Control Center over the running game on a handheld: eight sections from Quick to Power, then keyboard, mouse, overlay, touch mode and shortcuts, and at the bottom Return to stream, Disconnect and Quit game.',
    de: 'Das Kontrollzentrum über dem laufenden Spiel auf einem Handheld: acht Bereiche von „Schnell“ bis „Ein/Aus“, darunter Tastatur, Maus, Overlay, Touch-Modus und Kürzel, unten „Zurück zum Stream“, „Trennen“ und „Spiel beenden“.',
  },
  'tv-home': {
    en: 'Nightjar on a TV: the last game, Racing Game, fills the whole screen. The Resume button is selected, and the recently played games are in a row below.',
    de: 'Nightjar auf dem Fernseher: Das letzte Spiel, Racing Game, füllt den ganzen Bildschirm. Der Knopf „Fortsetzen“ ist ausgewählt, darunter stehen die zuletzt gespielten Spiele in einer Reihe.',
  },
  'desktop-home': {
    en: 'Nightjar on a computer: Racing Game fills Home with a Resume button, and the recently played games are below.',
    de: 'Nightjar am Computer: Racing Game füllt die Startseite, mit dem Knopf „Fortsetzen“, darunter stehen die zuletzt gespielten Spiele.',
  },
  'desktop-controllers': {
    en: 'The Controller Studio on a computer: a drawing of the connected PlayStation controller shows the pressed button, the right stick and the trigger, and a curve beside it shows how the stick responds.',
    de: 'Das Controller-Studio am Computer: Eine Zeichnung des angeschlossenen PlayStation-Controllers zeigt die gedrückte Taste, den rechten Stick und den Trigger, daneben steht die Kennlinie des Sticks.',
  },
  'console-home': {
    en: 'Rubylight’s settings page on the PC: Racing Game is playing on the living room TV in 4K at 60 fps, with buttons to disconnect, suspend or quit it, and the games below.',
    de: 'Die Einstellungsseite von Rubylight auf dem PC: Racing Game läuft auf dem Wohnzimmer-TV in 4K mit 60 fps, mit Knöpfen zum Trennen, Pausieren und Beenden, darunter die Spiele.',
  },
}

/** A picture by its name. */
export function shotOf(id: string): Shot {
  const alt = alts[id]
  if (!alt) throw new Error(`src/data/shots.ts has no picture called ${id}.`)
  return { alt, files: { en: files(id, 'en'), de: files(id, 'de') } }
}
