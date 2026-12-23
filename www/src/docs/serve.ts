/** Hands out the files that belong to the help pages: their pictures and the search index. Each kind of file needs a
 *  route of its own with the extension in its name, because the site's other addresses all end with a slash. */

import type { APIRoute, GetStaticPaths } from 'astro'
import { check, pictures } from './index.ts'
import { files } from './search.ts'

interface Served {
  getStaticPaths: GetStaticPaths
  GET: APIRoute
}

const types: Record<string, string> = { js: 'text/javascript', json: 'application/json', webp: 'image/webp', svg: 'image/svg+xml' }

function served(extension: string, names: () => Promise<Iterable<string>>, body: (name: string) => Promise<Buffer | undefined>): Served {
  const end = `.${extension}`
  return {
    getStaticPaths: async () => [...(await names())].filter((name) => name.endsWith(end)).map((name) => ({ params: { file: name.slice(0, -end.length) } })),
    GET: async ({ params }) => {
      const found = await body(`${params['file']}${end}`)
      return found ? new Response(new Uint8Array(found), { headers: { 'content-type': types[extension] ?? 'application/octet-stream' } }) : new Response(null, { status: 404 })
    },
  }
}

/** A picture is known once a page has asked for it, so a build renders the pages first. */
export const media = (extension: 'webp' | 'svg') =>
  served(
    extension,
    async () => {
      await check()
      return pictures.files.keys()
    },
    async (name) => pictures.files.get(name)?.body(),
  )

export const search = (extension: string) =>
  served(
    extension,
    async () => (await files()).keys(),
    async (name) => (await files()).get(name),
  )
