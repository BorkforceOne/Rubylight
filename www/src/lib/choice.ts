/** The choice on /works/ and on the home page: one graphics card and one screen. What somebody chose is kept in the page's
 *  address and nowhere else. What the browser says about the PC is only a suggestion and never leaves the browser, so it
 *  goes into no address and no link: those are sent to the server. */

import type { Lang } from '../i18n/routes.ts'
import { type Visitor, visitor } from './visitor.ts'

export type Result = 'yes' | 'steps' | 'no'

export interface Choice {
  /** The id of an answer in `cards` (src/data/works.ts). */
  card: string
  /** The id of an answer in `devices`. */
  screen: string
}

/** What everyone on the page hears about the choice. */
export interface Chosen extends Choice {
  /** The screen in the paper house: tv, handheld, phone or laptop. */
  lights: string
  result: Result
  /** The halves somebody chose, in the lists or through the address. The rest is a suggestion. */
  known: Partial<Choice>
}

/** One half of the choice, as far as the answer to both together needs it. */
export interface Half {
  id: string
  result: Result
  /** Its own words beside the mark, where it has some. */
  verdict?: string | undefined
}

const words = {
  works: { en: 'Yes, that works', de: 'Ja, das geht' },
  steps: { en: 'Yes, step by step', de: 'Ja, Schritt für Schritt' },
  no: { en: 'No, but there’s another way', de: 'Nein, aber es gibt einen anderen Weg' },
  look: { en: 'Find your card in two steps', de: 'Finde deine Karte in zwei Schritten' },
} as const

/** The answer to a card and a screen together, in one line. A no comes first, and it names the way that does work. */
export function together(card: Half, screen: Half, lang: Lang): { result: Result; text: string } {
  const no = [card, screen].find((half) => half.result === 'no')
  if (no) return { result: 'no', text: no.verdict ?? words.no[lang] }
  if (card.id === 'unknown') return { result: 'steps', text: words.look[lang] }
  const result = card.result === 'steps' || screen.result === 'steps' ? 'steps' : 'yes'
  // what the screen plays with says more than the chip in the PC
  return { result, text: screen.verdict ?? card.verdict ?? words[result === 'yes' ? 'works' : 'steps'][lang] }
}

/** What an address asks for: ?card=nvidia&screen=fire-tv, or the anchor of an answer. */
export function read(address: { search: string; hash: string }, cards: readonly string[], screens: readonly string[]): Partial<Choice> {
  const query = new URLSearchParams(address.search)
  const find = (name: string, known: readonly string[]) => [query.get(name) ?? '', address.hash.slice(1)].find((id) => known.includes(id))
  const card = find('card', cards)
  const screen = find('screen', screens)
  return { ...(card && { card }), ...(screen && { screen }) }
}

/** The query for a choice or one half of it; whatever else is in the query stays. */
export function write(search: string, choice: Partial<Choice>): string {
  const query = new URLSearchParams(search)
  for (const [name, id] of Object.entries(choice)) query.set(name, id)
  const text = String(query)
  return text && `?${text}`
}

/** The graphics card behind WebGL's name for it, for example
 *  "ANGLE (NVIDIA, NVIDIA GeForce RTX 4070 (0x00002786) Direct3D11 vs_5_0 ps_5_0, D3D11)".
 *  Firefox names one card for a whole family, "or similar": then only the maker is true. */
export function recognise(renderer: string): { card: string; name: string } | undefined {
  const name = renderer
    .replace(/^ANGLE \((?:(?:NVIDIA|AMD|ATI|Intel)(?: Corporation| Technologies Inc\.)?, )?/i, '')
    .replace(/\((?:R|TM|C)\)/gi, '')
    .replace(/\s*(?:\(0x|Direct3D|OpenGL|D3D\d|[,/)]).*$/i, '')
    .replace(/\s+/g, ' ')
    .trim()
  const as = (card: string, maker: string) => ({ card, name: /or similar/i.test(renderer) ? maker : name })
  // the small ones that can only decode: RX 6300, 6400, 6500 and their Radeon Pro sisters
  if (/\b(?:RX |W)6[345]\d\d/i.test(name)) return as('rx-6400', 'AMD Radeon')
  // these can't encode either: beside them, the chip in the processor streams
  if (/\b(?:GT 1030|MX(?:1[135]|2[35]|3[35]|45)0)\b/i.test(name)) return as('two-cards', 'NVIDIA GeForce')
  if (/nvidia|geforce|quadro/i.test(name)) return as('nvidia', 'NVIDIA GeForce')
  if (/radeon/i.test(name)) return as('radeon', 'AMD Radeon')
  if (/\bintel\b/i.test(name)) return as('intel', 'Intel')
  return undefined
}

/** What this browser calls the graphics card, if it says. */
function renderer(): string {
  const gl = document.createElement('canvas').getContext('webgl', { powerPreference: 'high-performance' })
  if (!gl) return ''
  const plain = String(gl.getParameter(gl.RENDERER))
  // Chrome and Edge keep the real name behind an extension; Firefox warns about it and needs none
  const more = plain.includes('WebKit') ? gl.getExtension('WEBGL_debug_renderer_info') : null
  const name = more ? String(gl.getParameter(more.UNMASKED_RENDERER_WEBGL)) : plain
  gl.getExtension('WEBGL_lose_context')?.loseContext()
  return name
}

/** On a Windows PC, the card in it. Anywhere else the PC with the games is another one. */
export const guessCard = () => (visitor() === 'windows' ? recognise(renderer()) : undefined)

/** Whoever reads this on a TV, a phone or a tablet probably means that one. */
const held: Partial<Record<Visitor, string>> = {
  android: 'android',
  iphone: 'iphone',
  ipad: 'iphone',
  androidtv: 'android-tv',
  firetv: 'fire-tv',
  lgtv: 'lg',
  samsungtv: 'samsung',
}
export const guessScreen = (who: Visitor = visitor()) => held[who]

let now: Chosen | undefined

/** Tells the page about a choice. */
export function tell(chosen: Chosen) {
  now = chosen
  document.dispatchEvent(new CustomEvent('choice', { detail: chosen }))
}

/** Calls with the choice as it is, and again whenever it changes. */
export function onChoice(call: (chosen: Chosen) => void) {
  if (now) call(now)
  document.addEventListener('choice', (event) => call((event as CustomEvent<Chosen>).detail))
}
