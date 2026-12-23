/** Which documents become pages, and where. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { isGuide, neighbours, openLibrary, shelves, slugOf } from '../src/docs/library.ts'
import { descriptions } from '../src/docs/places.ts'
import { openRepository } from '../src/docs/repository.ts'
import { library } from './docs-fake.ts'

test('addresses are short, in lower case and without the folder', () => {
  assert.equal(slugOf('docs/getting-started.md'), 'getting-started')
  assert.equal(slugOf('client/docs/TROUBLESHOOTING.md'), 'troubleshooting')
  assert.equal(slugOf('client/docs/protocol/HOST-CURSOR.md'), 'protocol/host-cursor')
  assert.equal(slugOf('docs/some_File v2.md'), 'some-file-v2')
})

test('a new document gets a page, a place and a warning', () => {
  const { byFile, warnings, guides } = library({
    'docs/getting-started.md': '# Getting started',
    'docs/new-thing.md': '# A `new` thing',
    'client/docs/controls.md': '# Controls',
    'client/docs/new-pad.md': '# New pad',
    'client/docs/index.md': '# Nightjar documentation\n\n## Controllers\n\n[Controls](controls.md)\n\n[New pad](new-pad.md#setup)\n',
  })
  assert.deepEqual(byFile.get('docs/new-thing.md'), { file: 'docs/new-thing.md', product: 'rubylight', section: 'for-developers', label: 'A new thing', address: '/docs/new-thing/' })
  assert.equal(byFile.get('client/docs/new-pad.md')?.section, 'controllers', 'the section that links to it')
  assert.equal(byFile.get('client/docs/new-pad.md')?.address, '/docs/nightjar/new-pad/')
  assert.equal(warnings.length, 2)
  assert.match(warnings.join(), /docs\/new-thing\.md has no place/)
  assert.deepEqual(guides.map(({ file }) => file), ['docs/getting-started.md', 'docs/new-thing.md', 'client/docs/controls.md', 'client/docs/new-pad.md'])
})

test('a document that is gone only loses its page, and is named', () => {
  const { guides, warnings, missing } = library({ 'docs/getting-started.md': '# Getting started' })
  assert.deepEqual(guides.map(({ address }) => address), ['/docs/getting-started/'])
  assert.deepEqual(warnings, [])
  assert.ok(missing.includes('docs/privacy.md') && missing.includes('client/docs/controls.md'))
  assert.ok(!missing.includes('docs/getting-started.md'))
})

test('plans, audits and release notes are no guides', () => {
  const { guides } = library({ 'docs/new-design.md': '# Plan', 'docs/status.md': '# Status', 'docs/big-audit-2026-10-18.md': '# Audit', 'client/docs/redesign-8.md': '# Redesign' })
  assert.deepEqual(guides, [])
})

test('a guide is known by its name, whether it exists or not', () => {
  for (const file of ['docs/README.md', 'docs/anything.md', 'rust/README.md', 'client/protocol/desktop/README.md', 'client/docs/protocol/anything.md']) assert.equal(isGuide(file), true, file)
  for (const file of ['docs/new-design.md', 'docs/designs/README.md', 'docs/picture.webp', 'rust/RELEASE_NOTES.md', 'rust/PERFORMANCE.md', 'README.md', 'LICENSE']) assert.equal(isGuide(file), false, file)
})

test('two documents can’t share an address', () => {
  assert.throws(() => library({ 'docs/New.md': '# New', 'docs/new.md': '# New' }), /would both be \/docs\/new\//)
})

test('before and after stay within an app, the overview comes first', () => {
  const all = library({ 'docs/getting-started.md': '# A', 'docs/privacy.md': '# B', 'client/docs/controls.md': '# C' })
  const at = (file: string) => {
    const guide = all.byFile.get(file)
    assert.ok(guide)
    const { before, after } = neighbours(all, guide)
    return [before?.address, after?.address]
  }
  assert.deepEqual(at('docs/getting-started.md'), ['/docs/', '/docs/privacy/'])
  assert.deepEqual(at('docs/privacy.md'), ['/docs/getting-started/', undefined])
  assert.deepEqual(at('client/docs/controls.md'), ['/docs/nightjar/', undefined])
})

test('the repository’s own documents: every page has a place, and fixed addresses stay', () => {
  const all = openLibrary(openRepository())
  const address = (file: string) => all.byFile.get(file)?.address
  assert.equal(address('docs/README.md'), '/docs/')
  assert.equal(address('client/docs/index.md'), '/docs/nightjar/')
  assert.equal(address('docs/getting-started.md'), '/docs/getting-started/')
  assert.equal(address('client/docs/controls.md'), '/docs/nightjar/controls/')
  // the signing certificate's paperwork and the Play listing name these two
  assert.equal(address('docs/code-signing-policy.md'), '/docs/code-signing-policy/')
  assert.equal(address('docs/privacy.md'), '/docs/privacy/')
  for (const { address: one } of all.guides) assert.match(one, /^\/docs\/([a-z0-9-]+\/)+$/)
  for (const product of ['rubylight', 'nightjar'] as const) assert.ok(shelves(all, product).length > 7, product)
  for (const file of Object.keys(descriptions)) assert.ok(all.byFile.has(file), `${file} has a description and no page`)
  for (const file of ['rust/PERFORMANCE.md', 'rust/PERFORMANCE_WORK.md', 'docs/status.md', 'docs/code-signing.md', 'client/docs/early-decode.md']) assert.equal(all.byFile.has(file), false, file)
})
