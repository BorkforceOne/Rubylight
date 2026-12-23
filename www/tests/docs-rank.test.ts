/** The order of the answers in the search. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { type Candidate, meaning, near, rank, share } from '../src/docs/browser/rank.ts'

const page = (title: string, more: Partial<Candidate> = {}): Candidate => ({ score: 1, title, place: 'Rubylight › Get started', headings: [], text: '', ...more })

test('small words don’t carry a question', () => {
  assert.deepEqual(meaning('How do I update'), ['update'])
  assert.deepEqual(meaning('10-bit HDR'), ['10-bit', 'HDR'], 'as typed')
  assert.deepEqual(meaning('how to'), ['how', 'to'], 'unless there is nothing else')
  assert.deepEqual(meaning(' ? '), [])
})

test('how much of a question a line holds', () => {
  assert.equal(share('Controllers and touch', ['controller']), 1)
  assert.equal(share('Audio', ['sound']), 0.9)
  assert.equal(share('Bitrate', ['bit']), 0)
  assert.equal(share('HDR10 pictures', ['hdr', 'mouse']), 0.5)
  assert.equal(share('Wi-Fi', ['wifi']), 1)
  assert.equal(share('Anything', []), 0)
})

test('typing errors are fine, nonsense isn’t', () => {
  assert.equal(near('dualsense', 'dualsence'), true)
  assert.equal(near('stutter', 'stuttering'), true)
  assert.equal(near('xyz', 'xylophone'), false)
})

test('a title counts more than a word somewhere', () => {
  const order = rank('controllers', [page('Notes', { score: 9, text: 'controllers controllers' }), page('Controllers', { score: 3 })])
  assert.deepEqual(order, [1, 0])
})

test('of two titles with the same word, the shorter one comes first', () => {
  assert.deepEqual(rank('radeon', [page('Radeon RX 6300, 6400 and 6500'), page('AMD Radeon')]), [1, 0])
})

test('trouble leads to Troubleshooting, notes for developers come last', () => {
  const order = rank('black screen', [
    page('Black screen tests', { place: 'Rubylight › For developers', score: 5 }),
    page('Displays', { headings: ['Screen'], score: 2 }),
    page('Troubleshooting', { place: 'Rubylight › Troubleshooting', headings: ['The screen stays black'], score: 2 }),
  ])
  assert.deepEqual(order, [2, 1, 0])
})
