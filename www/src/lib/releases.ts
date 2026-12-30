/** Keeps the versions, dates and sizes on a page fresh between two builds. The browser asks this site's own server for
 *  the newest releases and nobody else; without an answer the numbers from the build stand.
 *
 *  An element with data-file="setup" (a name from data/releases.ts) is one file. Inside it, data-part says what an
 *  element shows: name, version, date, size or newest; link, notes, checksums and source are links; older is only seen
 *  while a newer release lacks the file. data-line="sudo apt install ./{name}" is a command with the file's name.
 *  One file's element may stand inside another's: what is in it belongs to the inner one. */

import { type FileKey, type Found, type Product, type Release, type Releases, checksum, checksums, forApple, live, megabytes, names, page, pick, productOf, source, version } from '../data/releases.ts'

const record = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null
const tag = (value: unknown): value is string => typeof value === 'string' && /^v?\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(value)

function release(value: unknown): value is Release {
  return (
    record(value) &&
    tag(value['tag']) &&
    typeof value['date'] === 'string' &&
    !Number.isNaN(Date.parse(value['date'])) &&
    Array.isArray(value['files']) &&
    value['files'].every((file: unknown) => record(file) && typeof file['name'] === 'string' && /^[\w.+-]+$/.test(file['name']) && Number.isSafeInteger(file['size']) && (file['size'] as number) > 0)
  )
}

/** The server's answer, if it is one; anything unexpected counts as no answer. */
export function read(data: unknown): Releases | undefined {
  if (!record(data)) return undefined
  const { checked, rubylight, nightjar } = data
  const whole = (list: unknown): list is Release[] => Array.isArray(list) && list.length > 0 && list.every(release)
  return typeof checked === 'string' && whole(rubylight) && whole(nightjar) ? { checked, rubylight, nightjar } : undefined
}

/** Below 0 when `a` is the older version, 0 when both are the same. */
export function compare(a: string, b: string): number {
  const [x, y] = [a, b].map((v) => v.replace(/^v/, '').split('.').map(Number)) as [number[], number[]]
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return (x[i] ?? 0) - (y[i] ?? 0)
  return 0
}

/** The newest release, if this version isn't the newest any more. */
export function newer(from: Releases, product: Product, than: string): Release | undefined {
  const [newest] = from[product]
  return newest && compare(newest.tag, than) > 0 ? newest : undefined
}

/** "22 December 2026" or „22. Dezember 2026“, the same for every reader. */
export const day = (iso: string, lang: string) => new Intl.DateTimeFormat(lang === 'de' ? 'de-DE' : 'en-US', { dateStyle: 'long', timeZone: 'Europe/Berlin' }).format(new Date(iso))

let answer: Promise<Releases | undefined> | undefined

/** Asks the server, once per page. */
export function fresh(): Promise<Releases | undefined> {
  answer ??= fetch(live, { signal: AbortSignal.timeout(8000) })
    .then(async (reply) => (reply.ok ? read(await reply.json()) : undefined))
    .catch(() => undefined)
  return answer
}

function fill(box: HTMLElement, found: Found, newest: Release, lang: string): void {
  const key = box.dataset['file'] as FileKey
  const product = productOf(key)
  const text: Record<string, string> = { name: found.file.name, version: version(found.release), newest: version(newest), date: day(found.release.date, lang), size: `${megabytes(found.file.size)} MB` }
  const link: Record<string, string> = { link: found.url, notes: page(product, found.release), checksums: checksums(product, found.release, forApple(key)), source: source(product, found.release) }
  const own = (selector: string) => [...box.querySelectorAll<HTMLElement>(selector)].filter((element) => element.closest('[data-file]') === box)
  for (const part of own('[data-part]')) {
    const kind = part.dataset['part'] ?? ''
    if (kind === 'checksum' && part instanceof HTMLAnchorElement) {
      const url = checksum(found)
      part.hidden = !url
      if (url) part.href = url
      else part.removeAttribute('href')
    } else if (part instanceof HTMLAnchorElement && link[kind]) part.href = link[kind]
    else if (kind === 'older') part.hidden = found.latest
    else if (kind in text) part.textContent = text[kind] ?? ''
    if (part instanceof HTMLTimeElement) part.dateTime = found.release.date
  }
  for (const line of own('[data-line]')) {
    const command = (line.dataset['line'] ?? '').replaceAll('{name}', found.file.name)
    const code = line.querySelector('code')
    const copy = line.querySelector<HTMLElement>('[data-copy]')
    if (code) code.textContent = command
    if (copy) copy.dataset['copy'] = command
  }
  box.dataset['tag'] = found.release.tag
  box.hidden = false
}

/** Shows these releases on the page. It only ever moves forward: an older answer changes nothing. */
function show(from: Releases): void {
  const lang = document.documentElement.lang
  for (const box of document.querySelectorAll<HTMLElement>('[data-file]')) {
    const key = box.dataset['file'] as FileKey
    const found = key in names ? pick(from, key) : undefined
    const newest = found && from[productOf(key)][0]
    if (found && newest && compare(found.release.tag, box.dataset['tag'] ?? '0.0.0') >= 0) fill(box, found, newest, lang)
  }
}

/** For a page's script: ask, then show. */
export async function refresh(): Promise<void> {
  const from = await fresh()
  if (from) show(from)
}
