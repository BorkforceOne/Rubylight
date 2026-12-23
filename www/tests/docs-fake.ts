/** A small made-up repository for the tests of the help pages. */

import { openLibrary } from '../src/docs/library.ts'
import type { Repository } from '../src/docs/repository.ts'

/** Files by their path. Every folder on the way exists too. */
export function repository(files: Record<string, string>): Repository {
  const all = Object.keys(files)
  return {
    root: '/nowhere',
    text(file) {
      const text = files[file]
      if (text === undefined) throw new Error(`there is no ${file}`)
      return text
    },
    kind: (entry) => (entry in files ? 'file' : all.some((file) => file.startsWith(`${entry}/`)) ? 'folder' : undefined),
    names: (folder) => [...new Set(all.filter((file) => file.startsWith(`${folder}/`)).map((file) => file.slice(folder.length + 1).split('/')[0] ?? ''))].sort(),
  }
}

export const indexes = {
  'docs/README.md': '# Rubylight documentation\n\n## Get started\n\n| I want to | Read |\n| --- | --- |\n| Begin | [Getting started](getting-started.md) |\n',
  'client/docs/index.md': '# Nightjar documentation\n\n## Controllers\n\n[Controls](controls.md)\n',
}

export const library = (files: Record<string, string>) => openLibrary(repository({ ...indexes, ...files }))
