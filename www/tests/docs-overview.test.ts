/** The overview pages: the task lists of the documentation indexes, in words that are quick to read. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { read } from '../src/docs/markdown.ts'
import { outdated, topics } from '../src/docs/overview.ts'

const line = 'Use the Control Center during a stream, or leave a game'
const index = read(`# Documentation\n\n## Everyday use\n\n| I want to | Read |\n| --- | --- |\n| ${line} | [Controls](a.md) · [Leaving](b.md) |\n| Do something new | [New](c.md) |\n`)

test('a line full of terms gets clearer words, any other stays as it is', () => {
  const [topic] = topics(index, 'client/docs/index.md', (_from, href) => ({ kind: 'site', href: `/${href}` }))
  assert.deepEqual(topic?.tasks, [
    { text: 'Use the menu during a stream, or leave a game', href: '/a.md', more: [{ text: 'Leaving', href: '/b.md' }] },
    { text: 'Do something new', href: '/c.md', more: [] },
  ])
})

test('clearer words whose line is gone are found', () => {
  const left = outdated([index])
  assert.ok(left.length > 0 && !left.includes(line))
  assert.deepEqual(outdated([index, read(`# More\n\n| I want to |\n| --- |\n${left.map((one) => `| ${one} |`).join('\n')}\n`)]), [])
})
