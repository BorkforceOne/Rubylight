/** Reads a finished build: for the checks (verify.mjs) and for what the web server needs to know (pack.mjs). */

import { createHash } from 'node:crypto'
import { readdirSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { parse } from 'parse5'

/** Every file below a folder, as the web sees it but without the first slash: 'pc/index.html'. */
export function list(folder) {
  return readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(folder, join(entry.parentPath, entry.name)).split(sep).join('/'))
    .sort()
}

/** Every element of a page in order, with its attributes and the text directly inside it. Also those in templates, and those for
 *  browsers without scripts. */
export function elements(html) {
  const found = []
  const walk = (node) => {
    if (node.tagName) {
      found.push({
        name: node.tagName,
        attributes: Object.fromEntries(node.attrs.map(({ prefix, name, value }) => [prefix ? `${prefix}:${name}` : name, value])),
        text: node.childNodes.map((child) => child.value ?? '').join(''),
      })
    }
    for (const child of [...(node.childNodes ?? []), ...(node.content?.childNodes ?? [])]) walk(child)
  }
  walk(parse(html, { scriptingEnabled: false }))
  return found
}

/** Scripts a browser runs; the others only carry data, like application/ld+json. */
const runs = /^$|^module$|^importmap$|^speculationrules$|javascript|ecmascript/i

const hash = (text) => `'sha256-${createHash('sha256').update(text).digest('base64')}'`

/** The content security policy under which exactly this site works: its own files, and the few scripts and styles that stand
 *  in the pages themselves by their fingerprints. `pages` holds every page's elements, `files` every file's name. */
export function policy(pages, files) {
  const inline = (wanted) => [...new Set(pages.flat().filter(wanted).map((element) => hash(element.text)))].sort()
  const scripts = inline(({ name, attributes, text }) => name === 'script' && text && runs.test(attributes.type ?? ''))
  const styles = inline(({ name, text }) => name === 'style' && text)
  // The search in the help pages is compiled to WebAssembly.
  const wasm = files.some((file) => /\.(wasm|pagefind)$/.test(file)) ? ["'wasm-unsafe-eval'"] : []
  return Object.entries({
    'default-src': ["'none'"],
    'script-src': ["'self'", ...scripts, ...wasm],
    'style-src': ["'self'", ...styles],
    'img-src': ["'self'"],
    'font-src': ["'self'"],
    'media-src': ["'self'"],
    'connect-src': ["'self'"],
    'worker-src': ["'self'"],
    'manifest-src': ["'self'"],
    'form-action': ["'self'"],
    'base-uri': ["'none'"],
    'frame-ancestors': ["'none'"],
  })
    .map(([name, values]) => `${name} ${values.join(' ')}`)
    .join('; ')
}
