/** Links in the documents: written for GitHub, shown on this site. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { notesOf, openLinks } from '../src/docs/links.ts'
import { read } from '../src/docs/markdown.ts'
import { library } from './docs-fake.ts'

const files = {
  'README.md': '# Rubylight\n\n## Download\n\n## Build it yourself\n',
  'client/README.md': '# Nightjar\n\n## Install\n',
  'LICENSE': 'GPL',
  'docs/getting-started.md': '# Getting started\n\n## Pair a device\n\n<a id="old-name"></a>\n\n## New name\n',
  'docs/privacy.md': '# Privacy\n',
  'docs/couch-menu-design.md': '# Design\n\n## Why\n',
  'docs/hardware-matrix.md': '# Hardware matrix\n\n## 4. Clients\n',
  'client/docs/controls.md': '# Controls\n\n## Touch modes\n',
  'rust/PERFORMANCE.md': '# Performance\n\n## A day\n\n10.11.12.13\n',
  'rust/RELEASE_NOTES.md': '# Notes\n\n## New in 8.0.2\n',
  'rust/host/src/main.rs': 'fn main() {}',
}
const all = library(files)
const resolve = openLinks(
  all,
  (file) => read(all.repository.text(file)).ids,
  (product, id) => (id === 'new-in-802' ? `/releases/${product}/8.0.2/` : undefined),
)
const from = (file: string) => (href: string, text = '') => {
  const target = resolve(file, href, text)
  return target.kind === 'site' || target.kind === 'out' ? target.href : target
}
const guide = from('docs/getting-started.md')
const controls = from('client/docs/controls.md')
const main = 'https://github.com/RamazanKara/Rubylight/blob/main'

test('links between guides', () => {
  assert.equal(guide('privacy.md'), '/docs/privacy/')
  assert.equal(guide('README.md'), '/docs/')
  assert.equal(guide('./README.md'), '/docs/')
  assert.equal(guide('../client/docs/controls.md#touch-modes'), '/docs/nightjar/controls/#touch-modes')
  assert.equal(controls('../../docs/getting-started.md#pair-a-device'), '/docs/getting-started/#pair-a-device')
  assert.equal(guide('/docs/privacy.md'), '/docs/privacy/')
})

test('links to a place on the same page', () => {
  assert.equal(guide('#pair-a-device'), '#pair-a-device')
  assert.equal(guide('#old-name'), '#old-name', 'a heading’s former name')
  assert.equal(guide('#Pair-a-Device'), '#pair-a-device', 'GitHub doesn’t mind capitals')
})

test('full GitHub addresses, as the two apps link each other', () => {
  assert.equal(controls(`${main}/docs/getting-started.md#pair-a-device`), '/docs/getting-started/#pair-a-device')
  assert.equal(guide('https://github.com/RamazanKara/nightjar/blob/main/docs/controls.md'), '/docs/nightjar/controls/')
  assert.equal(controls('https://github.com/RamazanKara/Rubylight/tree/main/rust'), 'https://github.com/RamazanKara/Rubylight/tree/main/rust')
})

test('the page with our test hardware is never linked', () => {
  for (const href of ['hardware-matrix.md', 'hardware-matrix.md#4-clients', `${main}/docs/hardware-matrix.md`, `${main.replace('main', 'v8.0.0')}/docs/hardware-matrix.md`]) {
    assert.deepEqual(guide(href), { kind: 'text', why: 'this site doesn\'t link to docs/hardware-matrix.md' }, href)
  }
})

test('what has no page leads to GitHub', () => {
  assert.equal(guide('../LICENSE'), `${main}/LICENSE`)
  assert.equal(guide('../rust/host/src/main.rs#L5'), `${main}/rust/host/src/main.rs#L5`)
  assert.equal(guide('../rust/host/'), 'https://github.com/RamazanKara/Rubylight/tree/main/rust/host')
  assert.equal(guide('couch-menu-design.md#why'), `${main}/docs/couch-menu-design.md#why`)
  assert.equal(guide('privacy.md#L12-L15'), `${main}/docs/privacy.md?plain=1#L12-L15`, 'lines of a document')
})

test('release notes have their own pages', () => {
  assert.equal(guide('../rust/RELEASE_NOTES.md'), '/releases/')
  assert.equal(guide('../rust/RELEASE_NOTES.md#new-in-802'), '/releases/rubylight/8.0.2/')
  assert.deepEqual(guide('../rust/RELEASE_NOTES.md#new-in-1'), { kind: 'broken', why: 'the release notes in rust/RELEASE_NOTES.md have no heading #new-in-1' })
  assert.equal(notesOf('client/RELEASE_NOTES.md'), 'nightjar')
  assert.equal(notesOf('rust/RELEASE_NOTES_OLD.md'), 'rubylight')
  assert.equal(notesOf('docs/RELEASE_NOTES.md'), undefined)
})

test('downloads and the apps’ own pages', () => {
  assert.equal(guide('../README.md#download'), '/download/')
  assert.equal(guide('../client/README.md#install'), '/download/')
  assert.equal(guide('../README.md'), '/')
  assert.equal(guide('../README.md#build-it-yourself'), `${main}/README.md#build-it-yourself`)
  assert.equal(guide('https://github.com/RamazanKara/Rubylight/releases/latest'), '/download/')
  assert.equal(guide('https://github.com/RamazanKara/nightjar', 'Nightjar'), '/nightjar/')
  assert.equal(guide('https://github.com/RamazanKara/nightjar', 'its source'), 'https://github.com/RamazanKara/nightjar')
})

test('other addresses stay', () => {
  for (const href of ['https://moonlight-stream.org/', 'https://github.com/RamazanKara/Rubylight/issues/12', 'https://localhost:47990', 'mailto:someone@example.com', 'moonlight://host']) assert.equal(guide(href), href)
  assert.equal(guide('https://rubylight.de/docs/privacy/#a'), '/docs/privacy/#a')
  assert.equal(guide('https://ramazankara.github.io/Rubylight/docs/privacy.html'), '/docs/privacy/')
})

test('a link to nothing is broken', () => {
  assert.deepEqual(guide('gone.md'), { kind: 'broken', why: 'there is no docs/gone.md' })
  assert.deepEqual(guide('privacy.md#gone'), { kind: 'broken', why: 'docs/privacy.md has no heading #gone' })
  assert.deepEqual(guide('#gone'), { kind: 'broken', why: 'the page has no heading #gone' })
  assert.deepEqual(guide('../../elsewhere.md'), { kind: 'broken', why: 'it leads out of the repository' })
  assert.deepEqual(guide(`${main}/docs/gone.md`), { kind: 'broken', why: 'there is no docs/gone.md' })
  assert.deepEqual(guide('couch-menu-design.md#gone'), { kind: 'broken', why: 'docs/couch-menu-design.md has no heading #gone' })
})

test('a file that is gone only costs its links, unless it was a guide', () => {
  assert.deepEqual(guide('../rust/host/src/gone.rs#L5'), { kind: 'text', why: 'there is no rust/host/src/gone.rs' })
  assert.deepEqual(guide('../rust/gone/README.md#why'), { kind: 'text', why: 'there is no rust/gone/README.md' })
  assert.deepEqual(guide('gone-design.md'), { kind: 'text', why: 'there is no docs/gone-design.md' })
  assert.deepEqual(guide('../client/docs/webos.md'), { kind: 'broken', why: 'there is no client/docs/webos.md' })
  assert.deepEqual(guide('../rust/README.md'), { kind: 'broken', why: 'there is no rust/README.md' }, 'a guide outside the folders')
})

test('nothing leads to a document with data from somebody’s home, old versions included', () => {
  for (const href of ['../rust/PERFORMANCE.md#a-day', 'https://github.com/RamazanKara/Rubylight/blob/v3.0.0/rust/PERFORMANCE.md']) {
    const target = resolve('docs/getting-started.md', href)
    assert.ok(target.kind === 'text', href)
    assert.match(target.why, /^rust\/PERFORMANCE\.md, line 5 shows somebody’s network address/)
  }
  assert.equal(guide('https://github.com/RamazanKara/Rubylight/blob/v3.0.0/docs/privacy.md'), 'https://github.com/RamazanKara/Rubylight/blob/v3.0.0/docs/privacy.md')
})
