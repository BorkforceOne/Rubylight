/** All guides: which documents become pages, under which address and in which order, and which ones stay away. */

import path from 'node:path'
import { folders, kept, notes, places, type Product, products, type SectionId, sections } from './places.ts'
import { type Finding, findPrivate } from './private.ts'
import type { Repository } from './repository.ts'

export interface Guide {
  /** 'client/docs/controls.md' */
  file: string
  product: Product
  /** Missing on the two overview pages. */
  section?: SectionId
  /** The short name in the navigation. */
  label: string
  /** '/docs/nightjar/controls/' */
  address: string
}

export interface Library {
  repository: Repository
  /** In reading order: Rubylight first, sections as in places.ts. Without the two overview pages. */
  guides: readonly Guide[]
  /** Every page by its document, the overview pages included. */
  byFile: ReadonlyMap<string, Guide>
  /** Things worth a look that don't stop a build. */
  warnings: readonly string[]
  /** Documents that have a place and don't exist. */
  missing: readonly string[]
  /** What a document gives away about somebody's home. In a guide it stops the build, and no page leads to any other
   *  document with such data, not even to an older version of it on GitHub. */
  findings(file: string): readonly Finding[]
}

const title = (text: string) => /^# +(.+?) *#*$/m.exec(text)?.[1]?.replaceAll(/[*_`]/g, '') ?? ''

/** 'client/docs/STEAM-Deck.md' becomes 'steam-deck'; protocol notes keep their folder. */
export function slugOf(file: string): string {
  return file
    .replace(/^(client\/)?docs\//, '')
    .replace(/\.md$/, '')
    .toLowerCase()
    .replaceAll(/[^a-z0-9/]+/g, '-')
}

/** Where a new document belongs: the section of its product's index that links to it first. */
function sectionFromIndex(index: string, link: string): SectionId | undefined {
  let current: string | undefined
  for (const line of index.split('\n')) {
    const heading = /^## +(.+?) *$/.exec(line)?.[1]
    if (heading) current = heading
    if (line.includes(`](${link})`) || line.includes(`](${link}#`)) return sections.find((section) => section.title === current)?.id
  }
  return undefined
}

const placed = new Set((Object.keys(products) as Product[]).flatMap((product) => [products[product].index, ...Object.values(places[product]).flatMap((list) => list.map(([file]) => file))]))

/** Whether a document is a guide, or would be one if it existed: it has a place, or it lies where the guides are. */
export function isGuide(file: string): boolean {
  const name = path.posix.basename(file)
  const left = kept.some((rule) => rule.test(file)) || Object.values(notes).some((one) => one.name.test(name))
  return placed.has(file) || (name.endsWith('.md') && !left && Object.values(folders).flat().includes(path.posix.dirname(file)))
}

export function openLibrary(repository: Repository): Library {
  const warnings: string[] = []
  const missing: string[] = []
  const guides: Guide[] = []
  const byFile = new Map<string, Guide>()
  const checked = new Map<string, { text: string; found: Finding[] }>()

  function findings(file: string): readonly Finding[] {
    if (!file.endsWith('.md') || repository.kind(file) !== 'file') return []
    const text = repository.text(file)
    const known = checked.get(file)
    if (known?.text === text) return known.found
    const found = findPrivate(text)
    checked.set(file, { text, found })
    return found
  }

  const add = (guide: Guide) => {
    guides.push(guide)
    byFile.set(guide.file, guide)
  }

  for (const product of Object.keys(products) as Product[]) {
    const { name, index, home } = products[product]
    byFile.set(index, { file: index, product, label: name, address: home })

    const extra = new Map<SectionId, Guide[]>()
    for (const folder of folders[product]) {
      for (const entry of repository.names(folder)) {
        const file = `${folder}/${entry}`
        if (placed.has(file) || !isGuide(file)) continue
        const section = sectionFromIndex(repository.text(index), path.posix.relative(path.posix.dirname(index), file)) ?? 'for-developers'
        const label = title(repository.text(file)) || entry
        extra.set(section, [...(extra.get(section) ?? []), { file, product, section, label, address: `${home}${slugOf(file)}/` }])
        warnings.push(`${file} has no place in src/docs/places.ts yet. It is shown under “${sections.find((s) => s.id === section)?.title}” as “${label}”.`)
      }
    }

    for (const section of sections) {
      for (const [file, label, slug] of places[product][section.id] ?? []) {
        if (repository.kind(file) === 'file') add({ file, product, section: section.id, label, address: `${home}${slug ?? slugOf(file)}/` })
        else missing.push(file)
      }
      for (const guide of extra.get(section.id) ?? []) add(guide)
    }
  }

  const addresses = new Map<string, string>()
  for (const { address, file } of byFile.values()) {
    const other = addresses.get(address)
    if (other) throw new Error(`${file} and ${other} would both be ${address}. Give one of them another address in src/docs/places.ts.`)
    addresses.set(address, file)
  }

  return { repository, guides, byFile, warnings, missing, findings }
}

/** The guides of one product, by section, in reading order. Empty sections are left out. */
export function shelves(library: Library, product: Product) {
  return sections
    .map((section) => ({ ...section, inner: 'inner' in section, guides: library.guides.filter((guide) => guide.product === product && guide.section === section.id) }))
    .filter((section) => section.guides.length > 0)
}

/** The guides before and after one, within its product. The overview comes before the first. */
export function neighbours(library: Library, guide: Guide): { before?: Guide; after?: Guide } {
  const all = [library.byFile.get(products[guide.product].index), ...library.guides.filter((other) => other.product === guide.product)]
  const at = all.findIndex((other) => other?.file === guide.file)
  return { before: all[at - 1], after: all[at + 1] }
}
