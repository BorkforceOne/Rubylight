/** The repository the help pages are made from: its files, and where they are on GitHub. */

import fs from 'node:fs'
import path from 'node:path'
import { links } from '../data/links.ts'

export const github = links.host
export const githubNightjar = links.client

export interface Repository {
  root: string
  /** The text of a file, always as it is on disk now, so that the development server shows changes. */
  text(file: string): string
  kind(entry: string): 'file' | 'folder' | undefined
  /** The names in a folder, sorted. An empty list when there is no such folder. */
  names(folder: string): string[]
}

/** The folder that holds docs/ and client/docs/: normally the one above www/.
 *  DOCS_FROM names another one, to try the pages with the documents of another branch. */
function findRoot(start = process.env['DOCS_FROM'] ?? process.cwd()): string {
  for (let folder = path.resolve(start); ; folder = path.dirname(folder)) {
    if (fs.existsSync(path.join(folder, 'docs/README.md')) && fs.existsSync(path.join(folder, 'client/docs/index.md'))) return folder
    if (folder === path.dirname(folder)) throw new Error(`No docs/README.md and client/docs/index.md in ${path.resolve(start)} or above it`)
  }
}

export function openRepository(root = findRoot()): Repository {
  const texts = new Map<string, { changed: number; text: string }>()
  const on = (entry: string) => path.join(root, entry)
  return {
    root,
    text(file) {
      const changed = fs.statSync(on(file)).mtimeMs
      const known = texts.get(file)
      if (known?.changed === changed) return known.text
      const text = fs.readFileSync(on(file), 'utf8').replaceAll('\r\n', '\n')
      texts.set(file, { changed, text })
      return text
    },
    kind(entry) {
      const found = fs.statSync(on(entry), { throwIfNoEntry: false })
      return found?.isDirectory() ? 'folder' : found?.isFile() ? 'file' : undefined
    },
    names(folder) {
      return fs.existsSync(on(folder)) ? fs.readdirSync(on(folder)).sort() : []
    },
  }
}
