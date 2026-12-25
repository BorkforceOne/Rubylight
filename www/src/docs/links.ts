/** Turns the documents' links into addresses of this site. The documents are written for GitHub: their links are
 *  relative paths, or full GitHub addresses where one app's guide points at the other's. */

import path from 'node:path'
import { isGuide, type Library } from './library.ts'
import { notes, type Product, unlinked } from './places.ts'
import { describe } from './private.ts'
import { github, githubNightjar } from './repository.ts'

export type Target =
  /** A page of this site, or a place on one. */
  | { kind: 'site'; href: string }
  /** Another website, GitHub included. */
  | { kind: 'out'; href: string }
  /** Nothing to lead to: the words stay, the link goes, and the build says so. */
  | { kind: 'text'; why: string }
  /** Broken. This stops the build. */
  | { kind: 'broken'; why: string }

/** What the links need to know about a document: the ids of its headings and anchors. */
export type Ids = (file: string) => ReadonlySet<string>
/** The page a heading of the release notes stands on, and its id there. */
export type NotesPlace = (product: Product, id: string) => string | undefined

const own = 'https://rubylight.de'

/** Pages of the project's former websites, and what took their place. Everything else there (package sources, the
 *  page with every device's full results) is still in use where it is. */
const former: Record<string, string> = {
  '/Rubylight/': '/',
  '/Rubylight/docs/privacy.html': '/docs/privacy/',
  '/Rubylight/docs/code-signing-policy.html': '/docs/code-signing-policy/',
  '/nightjar/': '/nightjar/',
  '/nightjar/privacy.html': '/docs/nightjar/privacy/',
}

/** Where an app's name leads when a document links it to its repository. */
const apps: Record<string, { name: string; page: string }> = {
  [github]: { name: 'Rubylight', page: '/' },
  [githubNightjar]: { name: 'Nightjar', page: '/nightjar/' },
}

/** The readme files' own sections that have a page here. Every other one stays on GitHub. */
const readmes: Record<string, { page: string; sections: Record<string, string> }> = {
  'README.md': { page: '/', sections: { download: '/download/', install: '/download/' } },
  'client/README.md': { page: '/nightjar/', sections: { download: '/download/', install: '/download/' } },
}

/** A heading's id as somebody wrote it: exactly, or with the wrong capitals. */
function among(ids: ReadonlySet<string>, id: string): string | undefined {
  return ids.has(id) ? id : ids.has(id.toLowerCase()) ? id.toLowerCase() : undefined
}

function decode(text: string): string {
  try {
    return decodeURIComponent(text)
  } catch {
    return text
  }
}

/** The product whose release notes a file belongs to. */
export function notesOf(file: string): Product | undefined {
  return (Object.keys(notes) as Product[]).find((product) => path.posix.dirname(file) === notes[product].folder && notes[product].name.test(path.posix.basename(file)))
}

export function openLinks(library: Library, ids: Ids, notesPlace: NotesPlace) {
  const { repository, byFile } = library

  /** A path in the repository, from its root. */
  function toFile(file: string, id: string, pinned?: { repo: string; at: string }): Target {
    const hash = id && `#${id}`
    if (unlinked.includes(file)) return { kind: 'text', why: `this site doesn't link to ${file}` }
    // An address for letters may stand in a document on GitHub, but not on this site's pages.
    const finding = library.findings(file).find(({ what }) => what !== 'e-mail address')
    const held = finding && ({ kind: 'text', why: `${file}, ${describe(finding)}` } as const)
    if (pinned) return held ?? { kind: 'out', href: `${pinned.repo}/${pinned.at}${hash}` }
    const kind = repository.kind(file)
    // Whoever moves a source file doesn't think of the guides that name it, so only a guide that is gone stops the build.
    if (!kind) return { kind: isGuide(file) ? 'broken' : 'text', why: `there is no ${file}` }
    // "guide.md#L12" means lines of the document itself, and those only GitHub can show.
    const lines = file.endsWith('.md') && /^L\d+(-L\d+)?$/.test(id)

    const page = byFile.get(file)
    if (page && !lines) {
      const found = id && among(ids(file), id)
      return found === undefined ? { kind: 'broken', why: `${file} has no heading #${id}` } : { kind: 'site', href: page.address + (found && `#${found}`) }
    }
    const product = notesOf(file)
    if (product && !lines) {
      if (!id) return { kind: 'site', href: '/releases/' }
      const href = notesPlace(product, id)
      return href ? { kind: 'site', href } : { kind: 'broken', why: `the release notes in ${file} have no heading #${id}` }
    }
    if (held) return held
    if (lines) return { kind: 'out', href: `${github}/blob/main/${encodeURI(file)}?plain=1${hash}` }

    const checked = file.endsWith('.md') && id ? among(ids(file), id) : id
    if (checked === undefined) return { kind: 'broken', why: `${file} has no heading #${id}` }
    const readme = readmes[file]
    const section = readme && (checked ? readme.sections[checked] : readme.page)
    if (section) return { kind: 'site', href: section }
    return { kind: 'out', href: `${github}/${kind === 'folder' ? 'tree' : 'blob'}/main/${encodeURI(file)}${checked && `#${checked}`}` }
  }

  function toAddress(href: string, text: string): Target {
    const app = apps[href.replace(/\/$/, '')]
    if (app?.name === text) return { kind: 'site', href: app.page }
    const url = new URL(href)
    const id = decode(url.hash.slice(1))
    if (url.origin === own) return { kind: 'site', href: url.pathname + url.hash }
    if (url.origin === 'https://ramazankara.github.io') {
      const now = former[url.pathname]
      return now ? { kind: 'site', href: now } : { kind: 'out', href }
    }
    for (const [repo, folder] of [[github, ''], [githubNightjar, 'client/']] as const) {
      if (!url.href.toLowerCase().startsWith(`${repo.toLowerCase()}/`)) continue
      const rest = decode(url.pathname).split('/').slice(3).join('/')
      if (rest === 'releases/latest') return { kind: 'site', href: '/download/' }
      const [, view, branch, file] = /^(blob|tree|raw)\/([^/]+)\/(.+?)\/?$/.exec(rest) ?? []
      if (!view || !branch || !file) continue
      return branch === 'main' ? toFile(folder + file, id) : toFile(folder + file, id, { repo, at: rest })
    }
    return { kind: 'out', href }
  }

  /** Where a link in the document `from` leads. `text` is what the link says. */
  return function resolve(from: string, href: string, text = ''): Target {
    if (/^https?:\/\//i.test(href)) return toAddress(href, text)
    if (/^[a-z][a-z\d+.-]*:/i.test(href)) return { kind: 'out', href }
    const [file = '', id = ''] = href.split('#', 2).map(decode)
    if (!file) {
      const found = among(ids(from), id)
      return found === undefined ? { kind: 'broken', why: `the page has no heading #${id}` } : { kind: 'site', href: `#${found}` }
    }
    const whole = file.startsWith('/') ? path.posix.normalize(file.slice(1)) : path.posix.join(path.posix.dirname(from), file)
    if (whole.startsWith('..')) return { kind: 'broken', why: 'it leads out of the repository' }
    return toFile(whole.replace(/\/$/, ''), id)
  }
}

export type Resolve = ReturnType<typeof openLinks>

/** The address of a guide's document on GitHub. Both apps are edited in the main repository. */
export const sourceOf = (file: string) => `${github}/blob/main/${file}`
