/** What the web server gets with the pages: the security policy, the compressed files and their times. And the checks before that. */

import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { type TestContext, test } from 'node:test'
import { brotliDecompressSync, gunzipSync } from 'node:zlib'
import sharp from 'sharp'
import { pack } from '../tools/pack.mjs'
import { elements, policy } from '../tools/site.mjs'
import { budget, verify } from '../tools/verify.mjs'

const sha = (text: string) => `'sha256-${createHash('sha256').update(text).digest('base64')}'`
const rule = (files: string[], ...pages: string[]) => Object.fromEntries(policy(pages.map(elements), files).split('; ').map((part) => [part.split(' ')[0], part.split(' ').slice(1)]))

/** A folder that is gone after the test. */
function folder(t: TestContext, files: Record<string, string | Buffer>) {
  const root = mkdtempSync(join(tmpdir(), 'site-'))
  t.after(() => rmSync(root, { recursive: true }))
  for (const [name, content] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), { recursive: true })
    writeFileSync(join(root, name), content)
  }
  return root
}

const page = (body: string, head = '') => `<!doctype html><html lang="en"><head>${named('x', 'x')}${head}</head><body>${body}</body></html>`
const named = (title: string, description: string) => `<title>${title}</title><meta name="description" content="${description}">`

test('the policy names each inline script and style once, by its fingerprint, and nothing in general', () => {
  const small = "document.documentElement.classList.add('js')"
  const rules = rule([], page('<script>x()</script>', `<script>${small}</script><style>a{b:c}</style>`), page('<noscript><style>d{e:f}</style></noscript>', `<script>${small}</script>`))
  assert.deepEqual(rules['script-src'], ["'self'", ...[sha(small), sha('x()')].sort()])
  assert.deepEqual(rules['style-src'], ["'self'", ...[sha('a{b:c}'), sha('d{e:f}')].sort()])
  assert.deepEqual(rules['default-src'], ["'none'"])
  assert.deepEqual(rules['frame-ancestors'], ["'none'"])
  assert.doesNotMatch(JSON.stringify(rules), /unsafe|\*|https?:|data:/)
})

test('scripts with a file and scripts that only carry data need no fingerprint', () => {
  const rules = rule([], page('<script src="/a/x.js"></script><script type="application/ld+json">{}</script><script type="module">y()</script><script type="speculationrules">{"prefetch":[]}</script>'))
  assert.deepEqual(rules['script-src'], ["'self'", ...[sha('y()'), sha('{"prefetch":[]}')].sort()])
})

test('WebAssembly is allowed only when the build has some', () => {
  assert.ok(!rule(['a/x.js'], page(''))['script-src']?.includes("'wasm-unsafe-eval'"))
  for (const file of ['search/wasm.en.pagefind', 'a/x.wasm']) assert.ok(rule([file], page(''))['script-src']?.includes("'wasm-unsafe-eval'"), file)
})

test('packing keeps the content, makes smaller copies and times that follow the content', async (t) => {
  const text = 'Rubylight 8.0.2 '.repeat(200)
  const site = { 'index.html': page(text), 'a/x.css': 'a{}', 'a/x.svg': '<svg xmlns="http://www.w3.org/2000/svg"><style>\n  text > tspan { fill: red }\n</style></svg>', 'og/en.png': Buffer.from('89504e47', 'hex') }
  const [one, other, changed, server] = [folder(t, site), folder(t, site), folder(t, { ...site, 'index.html': page(text.replaceAll('8.0.2', '8.0.3')) }), folder(t, {})]
  for (const build of [one, other, changed]) await pack(build, server)

  const plain = readFileSync(join(one, 'index.html'))
  assert.deepEqual(brotliDecompressSync(readFileSync(join(one, 'index.html.br'))), plain)
  assert.deepEqual(gunzipSync(readFileSync(join(one, 'index.html.gz'))), plain)
  assert.throws(() => statSync(join(one, 'a/x.css.br')), Error, 'a copy that would be larger')
  assert.throws(() => statSync(join(one, 'og/en.png.br')), Error, 'a picture')
  assert.equal(readFileSync(join(one, 'data/releases.json'), 'utf8'), readFileSync(new URL('../src/data/releases.json', import.meta.url), 'utf8'))

  const time = (build: string, file: string) => statSync(join(build, file)).mtimeMs
  for (const file of ['index.html', 'index.html.br', 'index.html.gz', 'og/en.png']) assert.equal(time(one, file), time(other, file), file)
  assert.equal(statSync(join(changed, 'index.html')).size, plain.length)
  assert.notEqual(time(changed, 'index.html'), time(one, 'index.html'), 'same size, other content')
  const line = readFileSync(join(server, 'policy.conf'), 'utf8')
  assert.match(line, /^add_header Content-Security-Policy "default-src 'none';[^"\n]+" always;$/m)
  assert.ok(line.includes(`style-src 'self' ${sha('\n  text > tspan { fill: red }\n')};`), 'a picture may be opened by itself')
})

/** Everything verify() finds wrong with a small site, page by page. */
async function findings(t: TestContext, files: Record<string, string | Buffer>) {
  return [...(await verify(folder(t, files))).problems.keys()].sort()
}

test('a sound site has no findings', async (t) => {
  const files = {
    'index.html': page(
      '<a href="/pc/">PC</a><a href="/pc/#install">Install</a><a href="#top">Up</a><a href="https://github.com/x">Code</a><a href="mailto:a@example.org">Mail</a><a href="/apk">App</a><img src="/a/x.png" srcset="/a/x.png 1x, /a/x.png 2x" alt="">',
      '<link rel="stylesheet" href="/a/x.css"><link rel="canonical" href="https://rubylight.de/"><script type="module" src="/a/x.js"></script>',
    ),
    'pc/index.html': page('<h2 id="install">Install</h2><a href="../">Home</a>'),
    '404.html': page('<a href="/">Home</a>', '<meta name="robots" content="noindex">'),
    'a/x.css': '@font-face{src:url("./x.woff2")}b{background:url(x.png)}',
    'a/x.js': 'import{a}from"./y.js";import("./z.js");location.href="https://github.com/RamazanKara"',
    'a/y.js': 'export const a=1',
    'a/z.js': 'export{}',
    'a/x.png': '',
    'a/x.woff2': '',
    'sitemap-0.xml': '<loc>https://rubylight.de/</loc><loc>https://rubylight.de/pc/</loc>',
    'site.webmanifest': '{"icons":[{"src":"/a/x.png"}]}',
  }
  assert.deepEqual(await findings(t, files), [])
})

test('dead links, missing files and missing anchors are found', async (t) => {
  const files = {
    'index.html': page('<a href="/gone/">x</a><a href="/pc">x</a><a href="/pc/#gone">x</a><img src="/a/gone.png" alt=""><noscript><img src="/a/gone-too.png" alt=""></noscript><template><img src="/a/gone-later.png" alt=""></template><video poster="/a/gone.webp"></video>'),
    'pc/index.html': page(''),
    'a/x.css': 'b{background:url(gone.webp)}',
    'a/x.js': 'import"./gone.js";import("./late.js")',
    'sitemap-0.xml': '<loc>https://rubylight.de/</loc><loc>https://rubylight.de/pc/</loc><loc>https://rubylight.de/old/</loc>',
  }
  assert.deepEqual(
    await findings(t, files),
    [
      './gone.js leads nowhere',
      './late.js leads nowhere',
      '/a/gone-later.png leads nowhere',
      '/a/gone-too.png leads nowhere',
      '/a/gone.png leads nowhere',
      '/a/gone.webp leads nowhere',
      '/gone/ leads nowhere',
      '/pc works only by a detour, write /pc/',
      '/pc/#gone: there is no “gone” on that page',
      'gone.webp leads nowhere',
      'https://rubylight.de/old/ leads nowhere',
      'the page for wrong addresses is missing',
    ].sort(),
  )
})

test('a title and a description that a search result would cut are found, except in guides and release notes', async (t) => {
  const long = `<!doctype html><html lang="en"><head>${named('t'.repeat(61), 'd'.repeat(161))}</head><body></body></html>`
  const files = {
    'index.html': `<!doctype html><html lang="en"><head>${named('t'.repeat(60), 'd'.repeat(160))}</head><body></body></html>`,
    'pc/index.html': long,
    'play/index.html': '<!doctype html><html lang="en"><head></head><body></body></html>',
    'docs/setup/index.html': long,
    'releases/rubylight/8.1.0/index.html': long,
    '404.html': page(''),
  }
  assert.deepEqual(await findings(t, files), [
    'has no description',
    'has no title',
    'its description is 161 characters long, a search result shows about 160',
    'its title is 61 characters long, a search result shows about 60',
  ])
})

test('the sitemap names the pages search engines may show, and only those', async (t) => {
  const hidden = page('', '<meta name="robots" content="noindex">')
  const files = {
    'index.html': page(''),
    'docs/privacy/index.html': page(''),
    'privacy/index.html': hidden,
    'legal/index.html': hidden,
    '404.html': hidden,
    'sitemap-0.xml': '<loc>https://rubylight.de/</loc><loc>https://rubylight.de/legal/</loc>',
  }
  const { problems } = await verify(folder(t, files))
  const rest = '; “unlisted” in astro.config.mjs decides that'
  assert.deepEqual(
    [...problems].map(([what, where]) => [what, ...where]),
    [[`is missing in the sitemap${rest}`, 'docs/privacy/index.html'], [`is in the sitemap and says noindex${rest}`, 'legal/index.html']],
  )
})

test('an AVIF that some iPhones leave blank is found', async (t) => {
  const kind = (chromaSubsampling: string, bitdepth: 8 | 10) => sharp({ create: { width: 32, height: 32, channels: 3, background: '#c33149' } }).avif({ chromaSubsampling, bitdepth, effort: 0 }).toBuffer()
  const files = {
    'index.html': page(''),
    '404.html': page(''),
    'plain.avif': await kind('4:2:0', 8),
    'colours.avif': await kind('4:4:4', 8),
    'bits.avif': await kind('4:2:0', 10),
  }
  const { problems } = await verify(folder(t, files))
  assert.deepEqual([...problems].map(([what, where]) => [what, ...where]), [['some iPhones leave this kind of AVIF blank; save it with 8 bits and 4:2:0', 'bits.avif', 'colours.avif']])
})

test('requests to other servers and everything the policy forbids are found', async (t) => {
  const files = {
    'index.html': page(
      '<img src="https://img.example/x.png" alt=""><iframe src="//video.example/1"></iframe><p style="color:red" onclick="x()">x</p><a href="javascript:x()">x</a><img src="data:image/gif;base64,R0lGOD" alt=""><svg><animate attributeName="opacity"></animate><animateMotion path="M0 0"></animateMotion></svg>',
      '<link rel="preconnect" href="https://fonts.example">',
    ),
    '404.html': page(''),
    'a/x.css': '@import "https://fonts.example/css";',
    'a/x.js': 'fetch("https://count.example/hit")',
    'a/x.svg': '<svg xmlns="http://www.w3.org/2000/svg"><path style="fill:red"/></svg>',
    'a/x.xyz': '',
  }
  assert.deepEqual(
    await findings(t, files),
    [
      'loads https://img.example/x.png from another server',
      'loads https://video.example/1 from another server',
      'loads https://fonts.example/ from another server',
      'loads https://fonts.example/css from another server',
      'names count.example; if it is only a plain link, add it to “named” in tools/verify.mjs',
      'style="color:red" on <p> is forbidden by the security policy, use a class',
      'onclick="…" on <p> is forbidden by the security policy',
      'style="…" in a picture is forbidden by the security policy as soon as somebody opens the picture by itself; use attributes like fill="…"',
      'a javascript: address is forbidden by the security policy',
      '<animate> is an inline style to Firefox, and those are forbidden by the security policy; use a CSS animation',
      'data:image/gif;base64,R0lGOD… is forbidden by the security policy, use a file',
      'the web server has no type for .xyz, add one to deploy/nginx.conf',
    ].sort(),
  )
})

test('an address from somebody’s home is found, a made-up one isn’t', async (t) => {
  const files = { 'index.html': page('Open 192.168.1.20 or localhost'), '404.html': page(''), 'pc/index.html': page('Open 192.168.77.5 on 00:1f:2e:3d:4c:5b') }
  const rest = '; if it is made up, add it to the list in src/docs/private.ts'
  assert.deepEqual(await findings(t, files), [`shows a hardware address, 00…${rest}`, `shows a network address, 19…${rest}`])
})

test('a page over the budget is found; what it fetches only later doesn’t count', async (t) => {
  const noise = Buffer.from(Array.from({ length: budget }, (_, i) => createHash('sha256').update(String(i)).digest()[0] ?? 0)).toString('base64')
  const build = folder(t, {
    'index.html': page('', '<script type="module" src="/a/x.js"></script>'),
    'later/index.html': page('', '<script type="module" src="/a/later.js"></script>'),
    '404.html': page(''),
    'a/x.js': 'import"./heavy.js"',
    'a/later.js': 'import("./heavy.js")',
    'a/heavy.js': `export const a="${noise}"`,
  })
  const { problems, weights } = await verify(build)
  assert.equal(weights[0]?.address, '/')
  assert.ok((weights[1]?.bytes ?? budget) < 1000)
  assert.deepEqual([...problems.values()].map((where) => [...where]), [['index.html']])
})

test('the image and the workflow ask for the same Node, and it’s new enough for this folder', () => {
  const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8')
  const image = /^FROM node:([\d.]+)-/m.exec(read('../Dockerfile'))?.[1]
  assert.ok(image)
  assert.equal(/node-version: '([\d.]+)'/.exec(read('../../.github/workflows/www.yml'))?.[1], image)
  const least = (JSON.parse(read('../package.json')) as { engines: { node: string } }).engines.node.replace('>=', '')
  assert.ok(image.localeCompare(least, 'en', { numeric: true }) >= 0, `${image} is older than ${least}`)
})
