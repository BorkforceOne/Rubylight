/** The documents' pictures: read from the repository, sized for the page, served from /docs/media/. */

import { createHash } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import sharp from 'sharp'
import type { Repository } from './repository.ts'

export interface Picture {
  /** The large version. */
  src: string
  srcset?: string
  width: number
  height: number
}

export interface MediaFile {
  /** The address below /docs/media/, without its extension. */
  name: string
  type: 'webp' | 'svg'
  body(): Promise<Buffer>
}

/** Twice the width of the text, and a smaller one for phones. */
const large = 1440
const small = 760

const shorter: [folder: string, address: string][] = [
  ['docs/media/', ''],
  ['client/docs/assets/', 'nightjar/'],
  ['client/site/assets/', 'nightjar/'],
]

function address(file: string): string {
  const [folder, short] = shorter.find(([folder]) => file.startsWith(folder)) ?? ['', '']
  return (short + file.slice(folder.length)).replace(/\.\w+$/, '').toLowerCase().replaceAll(/[^a-z0-9/]+/g, '-')
}

export function openPictures(repository: Repository) {
  /** Every file the pages asked for, by its address. */
  const files = new Map<string, MediaFile>()
  const known = new Map<string, { changed: number; picture: Promise<Picture> }>()

  function offer(name: string, type: MediaFile['type'], make: () => Promise<Buffer>): string {
    let body: Promise<Buffer> | undefined
    files.set(`${name}.${type}`, { name, type, body: () => (body ??= make()) })
    return `/docs/media/${name}.${type}`
  }

  async function read(file: string): Promise<Picture> {
    const bytes = await fs.promises.readFile(path.join(repository.root, file))
    // The content is part of the address, so that a browser never shows an old picture from its cache.
    const name = `${address(file)}-${createHash('sha256').update(bytes).digest('hex').slice(0, 8)}`
    const { width = 0, height = 0, format } = await sharp(bytes).metadata()
    if (!width || !height) throw new Error(`${file} has no size`)
    if (format === 'svg') return { src: offer(name, 'svg', async () => bytes), width, height }

    const version = (wide: number, end: string) => offer(name + end, 'webp', () => sharp(bytes).resize({ width: wide, withoutEnlargement: true }).webp({ quality: 86, effort: 5 }).toBuffer())
    const wide = Math.min(width, large)
    const src = version(wide, '')
    const srcset = wide > small * 1.3 ? `${version(small, '-small')} ${small}w, ${src} ${wide}w` : undefined
    return { src, srcset, width: wide, height: Math.round((height * wide) / width) }
  }

  return {
    files,
    get(file: string): Promise<Picture> {
      const changed = fs.statSync(path.join(repository.root, file)).mtimeMs
      const before = known.get(file)
      if (before?.changed === changed) return before.picture
      const picture = read(file)
      known.set(file, { changed, picture })
      return picture
    },
  }
}

export type Pictures = ReturnType<typeof openPictures>
