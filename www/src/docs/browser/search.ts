/** Asks the search index and shows what it finds. Pagefind loads only the parts of the index a word needs, all from
 *  this site, and nothing that is typed leaves the browser. */

import { meaning, near, rank, share } from './rank.ts'

interface Part {
  title: string
  url: string
  weighted_locations: { balanced_score: number }[]
}

interface Page {
  url: string
  excerpt: string
  content: string
  meta: Record<string, string>
  anchors: { element: string; text: string }[]
  sub_results: Part[]
}

interface Index {
  init(): Promise<void>
  search(words: string): Promise<{ results: { score: number; data(): Promise<Page> }[] } | null>
}

const folder = '/docs/search/'
/** So many pages are looked at, and so many are shown. */
const considered = 22
const shown = 8

/** Starts the script that comes with the index. */
export async function begin({ createInstance }: { createInstance(options: object): Index }): Promise<Index> {
  const made = createInstance({ basePath: folder, noWorker: true, excerptLength: 26, ranking: { termSimilarity: 1.2, pageLength: 0.6, termFrequency: 0.8, metaWeights: { title: 6, label: 4 } } })
  await made.init()
  return made
}

let index: Promise<Index> | undefined
function load(): Promise<Index> {
  index ??= import(/* @vite-ignore */ `${folder}pagefind.js`).then(begin).catch((error: unknown) => {
    index = undefined
    throw error
  })
  return index
}

function make<K extends keyof HTMLElementTagNameMap>(name: K, className: string, ...inside: (Node | string)[]): HTMLElementTagNameMap[K] {
  const element = document.createElement(name)
  if (className) element.className = className
  element.append(...inside)
  return element
}

/** The index marks what it found with <mark> in otherwise escaped text. Only that tag becomes an element. */
function excerpt(html: string): HTMLElement {
  const line = make('span', 'excerpt')
  const read = document.createElement('textarea')
  for (const [i, piece] of html.split(/<\/?mark>/).entries()) {
    read.innerHTML = piece
    line.append(i % 2 ? make('mark', '', read.value) : read.value)
  }
  return line
}

function link(href: string, title: string, ...more: HTMLElement[]): HTMLElement {
  const element = make('a', '', make('strong', '', title), ...more)
  element.href = href
  return make('li', '', element)
}

/** The parts of a page that say most about the question, by their headings first. */
function partsOf(page: Page, asked: readonly string[]): Part[] {
  const weight = (part: Part) => part.weighted_locations.reduce((sum, { balanced_score }) => sum + balanced_score, 0)
  const parts = page.sub_results.filter(({ url, title }) => url.includes('#') && title !== page.meta['title'])
  const most = Math.max(...parts.map(weight), Number.MIN_VALUE)
  return parts
    .map((part) => ({ part, value: 2 * share(part.title, asked) + weight(part) / most }))
    .filter(({ value }) => value > 0.4)
    .sort((a, b) => b.value - a.value)
    .slice(0, 3)
    .map(({ part }) => part)
}

function result(page: Page, asked: readonly string[]): HTMLElement {
  const { title = '', place = '' } = page.meta
  const parts = partsOf(page, asked)
  const item = link(page.url, title, make('span', 'place', place), excerpt(page.excerpt))
  if (parts.length > 0) {
    const list = make('ul', 'parts', ...parts.map((part) => link(part.url, part.title)))
    list.setAttribute('role', 'list')
    item.append(list)
  }
  return item
}

/** The best pages for a question, and how many there are in all. */
export async function answer(question: string, index = load()): Promise<{ pages: Page[]; all: number }> {
  const asked = meaning(question)
  const { results } = (await (await index).search(asked.join(' '))) ?? { results: [] }
  const looked = await Promise.all(results.slice(0, considered).map(async ({ score, data }) => ({ score, page: await data() })))
  const candidates = looked.filter(({ page }) => [...page.excerpt.matchAll(/<mark>(.*?)<\/mark>/g)].some(([, word = '']) => asked.some((one) => near(word, one))))
  const order = rank(
    question,
    candidates.map(({ score, page }) => ({
      score,
      title: `${page.meta['title']} ${page.meta['label'] ?? ''}`,
      place: page.meta['place'] ?? '',
      headings: page.anchors.filter(({ element }) => /^h\d$/.test(element)).map(({ text }) => text),
      text: page.content,
    })),
  )
  return { pages: order.slice(0, shown).flatMap((at) => candidates[at]?.page ?? []), all: results.length }
}

/** Called each time the box opens; wires it once. */
export function start(box: HTMLDialogElement): void {
  if (box.dataset['ready']) return
  box.dataset['ready'] = 'yes'
  const input = box.querySelector('input')
  const found = box.querySelector<HTMLElement>('[data-found]')
  const status = box.querySelector<HTMLElement>('[data-search-status]')
  if (!input || !found || !status) return
  const atFirst = [...found.childNodes]
  let latest = 0

  const say = (text: string) => {
    status.textContent = text
  }

  async function ask(): Promise<void> {
    const words = input?.value.trim() ?? ''
    const mine = ++latest
    if (words.length < 2) {
      found?.replaceChildren(...atFirst)
      say('')
      return
    }
    try {
      const { pages, all } = await answer(words)
      if (mine !== latest || !found) return
      found.scrollTop = 0
      if (pages.length === 0) {
        found.replaceChildren(make('p', 'hint', `Nothing found for “${words}”. Fewer or other words may help.`))
        say('Nothing found')
        return
      }
      const asked = meaning(words)
      const list = make('ul', 'results', ...pages.map((page) => result(page, asked)))
      list.setAttribute('role', 'list')
      found.replaceChildren(list)
      say(`${all} ${all === 1 ? 'page' : 'pages'} found${all > pages.length ? `, the best ${pages.length} are listed` : ''}`)
    } catch {
      if (mine !== latest || !found) return
      found.replaceChildren(make('p', 'hint', 'The search can’t start in this browser. The list of all guides is on the page behind this box.'))
      say('The search can’t start in this browser')
    }
  }

  let pause = 0
  input.addEventListener('input', () => {
    clearTimeout(pause)
    pause = window.setTimeout(ask, 120)
  })

  box.addEventListener('keydown', (event) => {
    const links = [...found.querySelectorAll<HTMLAnchorElement>('a')]
    const at = links.indexOf(document.activeElement as HTMLAnchorElement)
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const next = at + (event.key === 'ArrowDown' ? 1 : -1)
      if (next < 0) input.focus()
      else links[Math.min(next, links.length - 1)]?.focus()
    } else if (event.key === 'Enter' && document.activeElement === input) {
      event.preventDefault()
      // The answer to the last letters may still be on its way.
      clearTimeout(pause)
      void ask().then(() => found.querySelector('a')?.click())
    } else if (event.key.length === 1 && at >= 0 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      input.focus()
    }
  })

  // A result on the page that is already open only scrolls; the box has to go then.
  found.addEventListener('click', (event) => {
    const target = (event.target as HTMLElement).closest('a')
    if (target && !event.ctrlKey && !event.metaKey && !event.shiftKey) box.close()
  })

  if (input.value.trim()) void ask()
  else void load().catch(() => undefined)
}
