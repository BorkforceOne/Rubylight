/** The search index over all guides, the answers on other pages and the newer release notes, made with Pagefind. It is
 *  built from the same text as the pages, so the development server has a search too and nothing has to run after a
 *  build. */

import { readFileSync } from 'node:fs'
import { close, createIndex } from 'pagefind'
import { answers } from './answers.ts'
import { check, library, notesOf, releases, type Text, textOf } from './index.ts'
import type { Guide } from './library.ts'
import { recent } from './notes.ts'
import { products, sections } from './places.ts'

/** Where the browser finds the files. */
export const folder = '/docs/search/'

const escape = (text: string) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;')

/** One page as the index sees it: its title, where it belongs, and its text without the parts nobody searches for. */
function entry(text: Pick<Text, 'title' | 'html'>, place: string, weight: number, label = ''): string {
  const html = text.html
    .replaceAll(/<a class="here"[^>]*>#<\/a>/g, '')
    .replaceAll(/<button[^>]*>[^<]*<\/button>/g, '')
    .replaceAll(/<img\b[^>]*>|<wbr>/g, '')
  return `<!doctype html><html lang="en"><body data-pagefind-body data-pagefind-weight="${weight}"><h1 data-pagefind-meta="title" data-pagefind-weight="${weight * 10}">${escape(text.title)}</h1><p data-pagefind-meta="place" data-pagefind-ignore>${escape(place)}</p><p data-pagefind-meta="label" data-pagefind-ignore>${escape(label)}</p>${html}</body></html>`
}

function placeOf(guide: Guide): string {
  const section = sections.find(({ id }) => id === guide.section)
  return [products[guide.product].name, section?.title].filter(Boolean).join(' › ')
}

/** Guides for players come first; what is written for developers and older notes only when nothing else fits. */
const weightOf = (guide: Guide) => (sections.some((section) => section.id === guide.section && 'inner' in section) ? 0.35 : 1)

/** Pagefind also brings a ready-made interface, a worker and parts for other languages. */
const unused = /ui|component|playground|highlight|worker|unknown/

/** Pagefind's own script, with the licence it has to carry. The address in it only serves to take other addresses
 *  apart; it is ours, so that nobody has to wonder whether the script calls another server. */
function withLicence(script: Uint8Array): Buffer {
  const licence = readFileSync('node_modules/pagefind/LICENSE/LICENSE', 'utf8').trim()
  return Buffer.from(`/*! Pagefind, https://github.com/Pagefind/pagefind\n\n${licence}\n*/\n${Buffer.from(script).toString().replaceAll('example.com', 'rubylight.de')}`)
}

async function build(): Promise<Map<string, Buffer>> {
  await check()
  const { index, errors } = await createIndex({ forceLanguage: 'en', includeCharacters: '_' })
  if (!index) throw new Error(`The search index can’t be made: ${errors.join(', ')}`)
  const add = async (url: string, content: string) => {
    const { errors } = await index.addHTMLFile({ url, content })
    if (errors.length > 0) throw new Error(`${url} can’t be searched: ${errors.join(', ')}`)
  }
  for (const guide of library().guides) await add(guide.address, entry(await textOf(guide), placeOf(guide), weightOf(guide), guide.label))
  for (const answer of answers) await add(answer.address, entry(answer, answer.place, 1, answer.label))
  for (const product of ['rubylight', 'nightjar'] as const) {
    const all = releases(product)
    for (const release of all.filter((one) => recent(one, all))) {
      const text = await notesOf(release)
      await add(release.address, entry({ ...text, title: `${products[product].name} ${release.version}` }, 'What’s new', 0.2))
    }
  }
  const { files, errors: failed } = await index.getFiles()
  await close()
  if (failed.length > 0) throw new Error(`The search index can’t be made: ${failed.join(', ')}`)
  return new Map(files.filter(({ path }) => !unused.test(path)).map(({ path, content }) => [path, path === 'pagefind.js' ? withLicence(content) : Buffer.from(content)]))
}

let made: Promise<Map<string, Buffer>> | undefined

/** All files of the index by their path below the folder. Made once, when somebody first asks. */
export function files(): Promise<Map<string, Buffer>> {
  made ??= build().catch((error: unknown) => {
    made = undefined
    throw error
  })
  return made
}
