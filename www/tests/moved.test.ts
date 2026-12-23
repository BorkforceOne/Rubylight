/** The project's addresses from before rubylight.de: every page there leads to its successor, and a rename can't break one unnoticed. */

import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { makeMoved, moved } from '../tools/moved.mjs'
import { elements } from '../tools/site.mjs'

const folder = mkdtempSync(join(tmpdir(), 'moved-'))
after(() => rmSync(folder, { recursive: true, force: true }))

const pages = Object.entries(moved).flatMap(([site, list]) => Object.entries(list).map(([file, [to, sections = {}]]) => ({ file: `${site}/${file}`, to, sections })))
const addresses = pages.filter(({ to }) => to.startsWith('/')).flatMap(({ to, sections }) => [to, ...Object.values(sections).map((section) => (section.startsWith('#') ? to + section : section))])

/** A build with every page the old ones lead to, and with nothing else in it. */
function build(name: string, without = '') {
  for (const address of new Set(addresses.map((address) => new URL(address, 'https://rubylight.de').pathname))) {
    if (address === without) continue
    const ids = addresses.filter((other) => other.startsWith(`${address}#`) && other !== without).map((other) => `<p id="${other.split('#')[1]}"></p>`)
    mkdirSync(join(folder, name, address), { recursive: true })
    writeFileSync(
      join(folder, name, address, 'index.html'),
      `<!doctype html><title>Title of ${address}</title><meta name="description" content="A &quot;quote&quot;"><meta property="og:image" content="https://rubylight.de/og/en.jpg">
      <h1>Heading of ${address}</h1>${ids.join('')}<article class="guide-text" data-astro-cid-1><h2 id="a">Section<a class="here" href="#a">#</a></h2><p>Text of ${address} with <a href="/docs/">a link</a></p></article>
      <a href="https://github.com/RamazanKara/Rubylight/blob/main${address}.md"> This guide on GitHub </a>`,
    )
  }
  return join(folder, name)
}

const read = (file: string) => readFileSync(join(folder, 'made', file), 'utf8')

test('every old address leads to its new page, also without scripts', () => {
  assert.equal(makeMoved(build('build'), join(folder, 'made')), pages.length)
  for (const { file, to } of pages) {
    const page = read(file)
    const address = to.startsWith('/') ? `https://rubylight.de${to}` : to
    assert.equal(elements(page).find(({ attributes }) => attributes.rel === 'canonical')?.attributes.href, address, file)
    assert.ok(page.includes(`<noscript><meta http-equiv="refresh" content="0; url=${address}"></noscript>`), file)
    assert.ok(elements(page).some(({ name, attributes }) => name === 'a' && attributes.href === address), file)
    assert.match(page, file.includes('/de/') ? /<html lang="de">[^]*Diese Seite ist umgezogen/ : /<html lang="en">[^]*This page has moved/)
  }
  assert.match(read('rubylight/404.html'), /noindex/)
})

test('a link that is shared keeps its title and picture', () => {
  const found = elements(read('nightjar/index.html'))
  assert.equal(found.find(({ name }) => name === 'title')?.text, 'Title of /nightjar/')
  assert.equal(found.find(({ attributes }) => attributes.name === 'description')?.attributes.content, 'A "quote"')
  assert.equal(found.find(({ attributes }) => attributes.property === 'og:image')?.attributes.content, 'https://rubylight.de/og/en.jpg')
})

test('while rubylight.de doesn’t answer, the page says so and leads to the guide on GitHub', () => {
  assert.match(read('rubylight/docs/frame-warp.html'), /class="away">[^<]*<a href="https:\/\/github\.com\/RamazanKara\/Rubylight\/blob\/main\/docs\/frame-warp\/\.md">/)
})

test('what app stores and installers link to can still be read at the old address', () => {
  for (const [file, to] of [
    ['nightjar/privacy.html', '/docs/nightjar/privacy/'],
    ['rubylight/docs/privacy.html', '/docs/privacy/'],
    ['rubylight/docs/code-signing-policy.html', '/docs/code-signing-policy/'],
  ] as const) {
    const page = read(file)
    assert.ok(page.includes(`<h1>Heading of ${to}</h1>`) && page.includes(`Text of ${to} with <a href="https://rubylight.de/docs/">`), file)
    assert.doesNotMatch(page, /class="here"|data-astro/)
  }
  assert.doesNotMatch(read('rubylight/docs/features.html'), /<main>/)
})

test('a page or section that is gone stops the build and is named', () => {
  assert.throws(() => makeMoved(build('no-page', '/docs/webhooks/'), join(folder, 'other')), /\/docs\/webhooks\/, which isn't there/)
  assert.throws(() => makeMoved(build('no-section', '/download/#iphone'), join(folder, 'other')), /\/download\/#iphone, and there is no “iphone”/)
})
