/** The release notes: one page per version. The long files are cut at their "New in X" headings; everything between
 *  those that is no version (notes for maintainers, unreleased parts) stays out. */

import GithubSlugger from 'github-slugger'
import type { Element, ElementContent, Root } from 'hast'
import { SKIP, visit } from 'unist-util-visit'
import { releases as published } from '../data/releases.ts'
import type { Library } from './library.ts'
import { apostrophes, type Document, element, plain, read, words } from './markdown.ts'
import { notes, type Product, products } from './places.ts'
import dates from './release-dates.json' with { type: 'json' }
import { github, githubNightjar } from './repository.ts'

export interface Release {
  product: Product
  /** '8.0.2', '3.0.0-rc.1' */
  version: string
  /** '/releases/rubylight/8.0.2/' */
  address: string
  /** '2026-12-22'; missing while a version is still being prepared. */
  date: string | undefined
  /** The version on GitHub, with its files. Missing before a version is published, and for a few old ones. */
  github: string | undefined
  /** The document it stands in. */
  file: string
  markdown: string
}

/** The release candidates of 2.0.0 are called rc.30, rc.29 … in the notes. */
const full = (name: string) => (/^rc\.\d+$/.test(name) ? `2.0.0-${name}` : name)
/** Up to 2.1.0 the names on GitHub had no "v". */
const tagOf = (version: string) => (/^2\.[01]\./.test(version) ? version : `v${version}`)
const fence = /^ {0,3}(`{3,}|~{3,})/

/** The lines of a document that are headings, with their place; lines inside code don't count. */
function* headings(lines: readonly string[]): Generator<{ at: number; depth: number; text: string }> {
  let open: string | undefined
  for (const [at, line] of lines.entries()) {
    const mark = fence.exec(line)?.[1]
    if (mark && (!open || (mark[0] === open[0] && mark.length >= open.length))) open = open ? undefined : mark
    const [, hashes, text] = open ? [] : (/^ {0,3}(#{1,6}) +(.+?) *#*$/.exec(line) ?? [])
    if (hashes && text) yield { at, depth: hashes.length, text }
  }
}

/** Cuts a document into its versions. Their own headings move up, so that a page's sections start at the second level. */
export function split(markdown: string): { version: string; markdown: string }[] {
  const lines = markdown.split('\n')
  const all = [...headings(lines)]
  const found: { version: string; markdown: string }[] = []
  for (const [i, heading] of all.entries()) {
    const name = heading.depth === 2 && /^New in (\S+)$/.exec(heading.text)?.[1]
    if (!name) continue
    const end = all.findIndex((other, at) => at > i && other.depth <= 2)
    const inside = all.slice(i + 1, end < 0 ? undefined : end)
    const up = Math.min(...inside.map(({ depth }) => depth)) - 2
    const part = lines.slice(heading.at + 1, end < 0 ? undefined : all[end]?.at)
    for (const { at, depth } of inside) part[at - heading.at - 1] = (part[at - heading.at - 1] ?? '').replace(/#+/, '#'.repeat(Math.min(depth - up, 4)))
    found.push({ version: full(name), markdown: part.join('\n').trim() })
  }
  return found
}

/** Where every heading of the whole document went: its id there, and the version and id it has now. */
export function moved(markdown: string): Map<string, { version: string; id: string }> {
  const places = new Map<string, { version: string; id: string }>()
  const slugger = new GithubSlugger()
  let version: string | undefined
  let own = new GithubSlugger()
  for (const { depth, text } of headings(markdown.split('\n'))) {
    const shown = plain(read(text, true).tree)
    const id = slugger.slug(shown)
    if (depth <= 2) {
      version = depth === 2 ? /^New in (\S+)$/.exec(text)?.[1] : undefined
      own = new GithubSlugger()
      if (version) places.set(id, { version: full(version), id: '' })
    } else if (version) places.set(id, { version: full(version), id: own.slug(shown) })
  }
  return places
}

const rank = (version: string) => version.split(/[.-]/).map((part) => (/^\d+$/.test(part) ? Number(part) : part))

/** Newest first. A preview (3.0.0-rc.1) comes before its release (3.0.0). */
export function newest(a: string, b: string): number {
  const [x, y] = [rank(a), rank(b)]
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const [m, n] = [x[i], y[i]]
    if (m === n) continue
    if (m === undefined || n === undefined) return m === undefined ? -1 : 1
    if (typeof m === 'number' && typeof n === 'number') return n - m
    return String(m) < String(n) ? 1 : -1
  }
  return 0
}

export function openNotes(library: Library) {
  const { repository } = library
  const files = (product: Product) => {
    const { folder, name } = notes[product]
    return repository.names(folder).filter((entry) => name.test(entry)).map((entry) => `${folder}/${entry}`)
  }

  let known: { from: string; list: Record<Product, Release[]> } | undefined
  function list(product: Product): readonly Release[] {
    const texts = (Object.keys(products) as Product[]).flatMap((one) => files(one).map((file) => [one, file, repository.text(file)] as const))
    const from = texts.map(([, , text]) => text).join('')
    if (known?.from !== from) {
      const all: Record<Product, Release[]> = { rubylight: [], nightjar: [] }
      for (const [one, file, text] of texts) {
        for (const { version, markdown } of split(text)) {
          if (all[one].some((other) => other.version === version)) continue
          const tag = tagOf(version)
          const date = published[one].find((release) => release.tag === tag)?.date.slice(0, 10) ?? (dates[one] as Record<string, string>)[version]
          const there = date && !(dates.notOnGitHub[one] as string[]).includes(version)
          all[one].push({
            product: one,
            version,
            address: `/releases/${one}/${version}/`,
            date,
            github: there ? `${one === 'rubylight' ? github : githubNightjar}/releases/tag/${tag}` : undefined,
            file,
            markdown,
          })
        }
        all[one].sort((a, b) => newest(a.version, b.version))
      }
      known = { from, list: all }
    }
    return known.list[product]
  }

  const maps = new Map<string, { text: string; map: ReturnType<typeof moved> }>()
  /** The address of a heading that was written as a place in one of the long documents. */
  function place(product: Product, id: string): string | undefined {
    for (const file of files(product)) {
      const text = repository.text(file)
      let entry = maps.get(file)
      if (entry?.text !== text) maps.set(file, (entry = { text, map: moved(text) }))
      const found = entry.map.get(id) ?? entry.map.get(id.toLowerCase())
      if (found) return `/releases/${product}/${found.version}/${found.id && `#${found.id}`}`
    }
    return undefined
  }

  return { list, place }
}

export type Notes = ReturnType<typeof openNotes>

/** Versions that have notes but no date: not published yet, or gone from the list of the newest ones without anybody
 *  writing the date down. */
export const undated = (list: readonly Release[]) => list.filter(({ product, version, date }) => !date && !(dates.notOnGitHub[product] as string[]).includes(version))

/** The first number of a version. */
export const major = ({ version }: Release) => Number.parseInt(version, 10)

/** The versions by their first number, newest first. */
export function byMajor(list: readonly Release[]): { major: number; releases: Release[] }[] {
  const groups = Map.groupBy(list, major)
  return [...groups].map(([major, releases]) => ({ major, releases })).sort((a, b) => b.major - a.major)
}

/** Whether a version belongs to the current first number or the one before. Search, on this site and elsewhere,
 *  leaves the older ones out: their notes describe a program that has changed since. */
export function recent(release: Release, all: readonly Release[]): boolean {
  return byMajor(all).findIndex((group) => group.major === major(release)) < 2
}

const long = new Intl.DateTimeFormat('en-US', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' })
const short = new Intl.DateTimeFormat('en-US', { day: 'numeric', month: 'short', timeZone: 'UTC' })
/** '22 December 2026' or '22 Dec'; empty while a version has no date. */
export const dayOf = ({ date }: Release, look: 'long' | 'short' = 'long') => (date ? (look === 'long' ? long : short).format(new Date(date)) : '')

/** "#144" and "@login" lead to GitHub, as they do in the release notes there. */
export function linkPeople(tree: Root, product: Product): void {
  const repo = product === 'rubylight' ? github : githubNightjar
  visit(tree, (node, index, parent) => {
    if (node.type === 'element' && ['a', 'code', 'pre'].includes(node.tagName)) return SKIP
    if (node.type !== 'text' || !parent || index === undefined) return undefined
    const pieces = node.value.split(/(?<![\w&/#])(#\d{1,5})\b|(?<![\w/@.])(@(?=[a-z\d-]*[a-z])[a-z\d](?:[a-z\d-]{0,37}[a-z\d])?)\b/i).filter((piece) => piece !== undefined && piece !== '')
    if (pieces.length < 2) return undefined
    const parts: ElementContent[] = pieces.map((piece) =>
      /^#\d+$/.test(piece) ? element('a', undefined, [words(piece)], { href: `${repo}/issues/${piece.slice(1)}` }) : /^@[a-z\d-]+$/i.test(piece) ? element('a', undefined, [words(piece)], { href: `https://github.com/${piece.slice(1)}` }) : words(piece),
    )
    parent.children.splice(index, 1, ...parts)
    return index + parts.length
  })
}

/** What a version is about: the bold names in its first list. Each gets an id, so that others can link to it. */
export function highlights(document: Document): { text: string; id: string }[] {
  const list = document.tree.children.find((node): node is Element => node.type === 'element' && node.tagName === 'ul')
  const slugger = new GithubSlugger()
  return (list?.children ?? []).flatMap((item) => {
    if (item.type !== 'element') return []
    const first = item.children.map((child) => (child.type === 'element' && child.tagName === 'p' ? child.children[0] : child)).find((child) => child && !(child.type === 'text' && !child.value.trim()))
    if (first?.type !== 'element' || first.tagName !== 'strong') return []
    const text = plain(first).replace(/ \([^)]*#\d+[^)]*\)/g, '').replace(/[.:,]+$/, '')
    let id = slugger.slug(text)
    while (document.ids.has(id)) id = slugger.slug(text)
    document.ids.add(id)
    item.properties['id'] = id
    return [{ text, id }]
  })
}

/** A line of the notes for the overview and for search engines. The co-op helper's name belongs in the guides. */
export const tidy = (text: string) => apostrophes(text.replace(/^Nucleus Co-op\b/, 'The co-op helper').replaceAll('Nucleus Co-op', 'the co-op helper'))

/** Old notes praise themselves or carry labels that are gone. Such lines stay in the notes and out of the overview. */
const loud = /experimental|\b(tested|verified|measured|massive|huge|biggest|fastest|zero|rock-solid|powerhouse|seamless)\b/i

/** The names for one line of the overview, as many as fit. */
export function inOneLine(names: readonly { text: string }[], room = 120): string {
  let line = ''
  for (const { text } of names) {
    if (loud.test(text)) continue
    if (line && line.length + text.length > room) break
    line += (line && ' · ') + tidy(text)
  }
  return line
}
