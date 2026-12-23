/** What a build says about the documents, and what stops it. Each test builds from a small repository of its own. */

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { type TestContext, test } from 'node:test'
import { indexes } from './docs-fake.ts'

const pages = new URL('../src/docs/index.ts', import.meta.url).href

function check(t: TestContext, files: Record<string, string>, environment: Record<string, string> = {}) {
  const root = mkdtempSync(join(tmpdir(), 'docs-'))
  t.after(() => rmSync(root, { recursive: true }))
  const all = { ...indexes, 'README.md': '# Rubylight\n', 'client/README.md': '# Nightjar\n', 'docs/getting-started.md': '# Getting started\n', 'client/docs/controls.md': '# Controls\n', ...files }
  for (const [name, text] of Object.entries(all)) {
    mkdirSync(dirname(join(root, name)), { recursive: true })
    writeFileSync(join(root, name), text)
  }
  const { status, stderr } = spawnSync(process.execPath, ['--input-type=module', '--eval', `await (await import('${pages}')).check()`], {
    env: { ...process.env, DOCS_FROM: root, NODE_ENV: 'production', SITE_RELEASE: '0', ...environment },
    encoding: 'utf8',
  })
  return { stops: status !== 0, says: stderr }
}

test('links that lead nowhere are named by their document, and the build goes on', (t) => {
  const { stops, says } = check(t, {
    'docs/getting-started.md': '# Getting started\n\n[One](../rust/gone.rs), [two](../rust/gone.rs), [three](../rust/PERFORMANCE.md)\n',
    'rust/PERFORMANCE.md': '# Performance\n\nMeasured at 10.11.12.13\n',
  })
  assert.equal(stops, false, says)
  assert.ok(says.includes('docs/getting-started.md lost 2 links, the words stay: there is no rust/gone.rs'), says)
  assert.ok(says.includes('docs/getting-started.md lost a link, the words stay: rust/PERFORMANCE.md, line 3 shows somebody’s network address (10…)'), says)
})

test('a guide that is gone stops the build when another one leads to it', (t) => {
  const { stops, says } = check(t, { 'docs/getting-started.md': '# Getting started\n\nRead [the next one](privacy.md).\n' })
  assert.equal(stops, true)
  assert.match(says, /docs\/getting-started\.md: the link privacy\.md is broken: there is no docs\/privacy\.md/)
})

test('a guide with data from somebody’s home stops the build, which says where it is and what to do', (t) => {
  const { stops, says } = check(t, { 'docs/privacy.md': '# Privacy\n\nOpen `https://10.11.12.13:47990`\n' })
  assert.equal(stops, true)
  assert.match(says, /docs\/privacy\.md, line 3 shows somebody’s network address \(10…\)\. Write 192\.168\.1\.20/)
  assert.doesNotMatch(says, /10\.11\.12\.13/)
})

test('a version without a date only stops the build for the server, which names the command', (t) => {
  const files = { 'rust/RELEASE_NOTES.md': '# Release notes\n\n## New in 99.0.0\n\nAll of it.\n' }
  const says = /Rubylight 99\.0\.0 has no date\. .*“npm run releases” in www\//
  const plain = check(t, files)
  assert.equal(plain.stops, false, plain.says)
  assert.match(plain.says, says)
  const image = check(t, files, { SITE_RELEASE: '1' })
  assert.equal(image.stops, true)
  assert.match(image.says, says)
})

test('a place without a document and clearer words without their line are named', (t) => {
  const { stops, says } = check(t, {})
  assert.equal(stops, false, says)
  assert.match(says, /docs\/privacy\.md has a place in src\/docs\/places\.ts and doesn’t exist/)
  assert.match(says, /No documentation index has the line “Pick a client for my device” any more/)
})

test('a guide that begins with too little for a search result is named, unless it has a sentence of its own', (t) => {
  const status = '\n\nStatus: version 3. The rest came later, and all of it is described here.\n'
  const { stops, says } = check(t, { 'docs/privacy.md': `# Privacy${status}`, 'docs/features.md': `# Features${status}` })
  assert.equal(stops, false, says)
  assert.match(says, /docs\/privacy\.md begins with too little for a search result/)
  assert.doesNotMatch(says, /docs\/features\.md begins/)
})
