/** The release notes: two long documents become one page per version. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { releases as published } from '../src/data/releases.ts'
import { read } from '../src/docs/markdown.ts'
import { byMajor, dayOf, highlights, inOneLine, linkPeople, moved, newest, openNotes, recent, split, undated } from '../src/docs/notes.ts'
import dates from '../src/docs/release-dates.json' with { type: 'json' }
import { library } from './docs-fake.ts'

const notes = `# Release notes

How to write them: keep it short.

## Unreleased

- Not out yet

## New in 8.0.3

Words about it.

### Fixed

- One

### Fixed

\`\`\`md
## New in 9.9.9
\`\`\`

## New in 8.0.2

#### Deep

Text

## For maintainers

Nobody needs this.

## New in rc.30

Old.
`

test('each version is cut out, everything else stays away', () => {
  const parts = split(notes)
  assert.deepEqual(parts.map(({ version }) => version), ['8.0.3', '8.0.2', '2.0.0-rc.30'])
  assert.equal(parts[0]?.markdown, 'Words about it.\n\n## Fixed\n\n- One\n\n## Fixed\n\n```md\n## New in 9.9.9\n```')
  assert.equal(parts[1]?.markdown, '## Deep\n\nText', 'its headings start at the second level')
  const all = parts.map(({ markdown }) => markdown).join()
  for (const gone of ['keep it short', 'Not out yet', 'Nobody needs this']) assert.equal(all.includes(gone), false, gone)
})

test('every heading of the long document is found again on its version’s page', () => {
  const places = moved(notes)
  assert.deepEqual(places.get('new-in-803'), { version: '8.0.3', id: '' })
  assert.deepEqual(places.get('fixed'), { version: '8.0.3', id: 'fixed' })
  assert.deepEqual(places.get('fixed-1'), { version: '8.0.3', id: 'fixed-1' })
  assert.deepEqual(places.get('deep'), { version: '8.0.2', id: 'deep' })
  assert.equal(places.has('for-maintainers'), false)
  assert.equal(places.has('new-in-999'), false)
})

test('newest first, a preview before its release', () => {
  const versions = ['3.0.0-rc.1', '8.0.2', '2.0.0-rc.9', '3.0.0', '8.0.10', '2.0.0-rc.30', '2.5.13']
  assert.deepEqual(versions.sort(newest), ['8.0.10', '8.0.2', '3.0.0', '3.0.0-rc.1', '2.5.13', '2.0.0-rc.30', '2.0.0-rc.9'])
})

test('both apps’ versions, older files included', () => {
  const { list, place } = openNotes(
    library({
      'rust/RELEASE_NOTES.md': notes,
      'rust/RELEASE_NOTES_OLD.md': '# Older\n\n## New in 8.0.2\n\nTwice\n\n## New in 1.2.3\n\n### Added\n',
      'client/RELEASE_NOTES.md': '# Nightjar\n\n## New in 8.0.2\n\nHello\n\n## Checklist\n\nFor maintainers\n',
    }),
  )
  assert.deepEqual(list('rubylight').map(({ version }) => version), ['8.0.3', '8.0.2', '2.0.0-rc.30', '1.2.3'])
  assert.deepEqual(list('nightjar').map(({ address }) => address), ['/releases/nightjar/8.0.2/'])
  assert.equal(place('rubylight', 'new-in-803'), '/releases/rubylight/8.0.3/')
  assert.equal(place('rubylight', 'added'), '/releases/rubylight/1.2.3/#added')
  assert.equal(place('nightjar', 'checklist'), undefined)

  const [first, , old] = list('rubylight')
  assert.ok(first && old)
  assert.deepEqual(byMajor(list('rubylight')).map(({ major, releases }) => [major, releases.length]), [[8, 2], [2, 1], [1, 1]])
  assert.equal(recent(first, list('rubylight')), true)
  assert.equal(recent(old, list('rubylight')), true)
  assert.equal(recent({ ...old, version: '1.2.3' }, list('rubylight')), false)
  assert.equal(dayOf({ ...first, date: '2026-12-02' }), 'December 2, 2026')
  assert.equal(dayOf({ ...first, date: '2026-12-02' }, 'short'), 'Dec 2')
  assert.equal(dayOf({ ...first, date: undefined }), '')
})

test('a version links to GitHub only where GitHub has it', () => {
  const { list } = openNotes(library({ 'rust/RELEASE_NOTES.md': ['99.0.0', '8.0.2', '2.5.3', '2.1.0', 'rc.30'].map((version) => `## New in ${version}\n\nText\n`).join('\n'), 'client/RELEASE_NOTES.md': '## New in 8.0.2\n' }))
  const page = 'https://github.com/RamazanKara/Rubylight/releases/tag'
  assert.deepEqual(list('rubylight').map(({ github }) => github), [undefined, `${page}/v8.0.2`, undefined, `${page}/2.1.0`, `${page}/2.0.0-rc.30`])
  assert.equal(list('nightjar')[0]?.github, 'https://github.com/RamazanKara/nightjar/releases/tag/v8.0.2')
  assert.deepEqual(undated(list('rubylight')).map(({ version }) => version), ['99.0.0'], 'the one that still has to come out')
})

test('every date in the release data is written down, before newer releases push it out', () => {
  for (const product of ['rubylight', 'nightjar'] as const) {
    for (const { tag, date } of published[product]) assert.equal((dates[product] as Record<string, string>)[tag.slice(1)], date.slice(0, 10), `${product} ${tag}: run npm run releases`)
  }
})

test('what a version is about', () => {
  const document = read('Lead.\n\n- **Couch menu (#12).** Opens with one button.\n- **Couch menu:** Again\n- Something small\n\n## Couch menu 1\n', true)
  assert.deepEqual(highlights(document), [{ text: 'Couch menu', id: 'couch-menu' }, { text: 'Couch menu', id: 'couch-menu-2' }])
  assert.ok(document.ids.has('couch-menu'), 'other pages may link to it')
})

test('the names for the overview fit on a line and don’t boast', () => {
  const names = ['One', 'The fastest ever', 'Two', 'x'.repeat(20), 'Three'].map((text) => ({ text }))
  assert.equal(inOneLine(names, 12), 'One · Two')
  assert.equal(inOneLine(names), `One · Two · ${'x'.repeat(20)} · Three`)
  assert.equal(inOneLine([]), '')
  assert.equal(inOneLine([{ text: "Nucleus Co-op doesn't start twice" }]), 'The co-op helper doesn’t start twice', 'its name stays in the guides')
})

test('issue numbers and people lead to GitHub, code and addresses don’t', () => {
  const { tree } = read('Fixed by @some-one in #12, `#13`, a@b.example, colour #1234567 and [#14](x).', true)
  linkPeople(tree, 'nightjar')
  const hrefs = [...JSON.stringify(tree).matchAll(/"href":"([^"]+)"/g)].map((match) => match[1])
  assert.deepEqual(hrefs.filter((href) => href?.startsWith('https://github.com')), ['https://github.com/some-one', 'https://github.com/RamazanKara/nightjar/issues/12'])
})
