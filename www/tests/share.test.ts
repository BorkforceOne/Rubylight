import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Share } from '../src/engine/share.ts'

/** Lets pictures come for some seconds; `takes` says how long one takes at a share. */
function run(share: Share, seconds: number, takes: (share: number) => number): number[] {
  const seen = [share.now]
  for (let time = 0; time < seconds; ) {
    const one = takes(share.now)
    time += one
    if (share.took(one)) seen.push(share.now)
  }
  return seen
}

test('a chip that keeps up draws every pixel', () => {
  for (const rate of [60, 90, 120, 144]) assert.deepEqual(run(new Share(0.4), 60, () => 1 / rate), [1], `${rate}`)
})

test('a chip that is too weak gets fewer pixels until it keeps up', () => {
  const share = new Share(0.4)
  const seen = run(share, 60, (now) => Math.max(1 / 60, 0.045 * now * now))
  assert.deepEqual(seen.map((s) => +s.toFixed(3)), [1, 0.78, 0.608])
  assert.deepEqual(run(share, 60, (now) => Math.max(1 / 60, 0.045 * now * now)), [share.now], 'and stays there')
})

test('where a picture waits for the next beat of the screen, one step is not given up too early', () => {
  const beat = 1 / 60
  const onScreen = (milliseconds: number) => (now: number) => Math.ceil((milliseconds / 1000 / beat) * now * now) * beat
  // 28 ms are two beats, and so are the 17 ms after one step; only the second step gets below one
  const share = new Share(0.375)
  assert.deepEqual(run(share, 60, onScreen(28)).map((s) => +s.toFixed(3)), [1, 0.78, 0.608])
  for (let needs = 17; needs <= 100; needs++) {
    const one = new Share(0.375)
    run(one, 120, onScreen(needs))
    assert.ok(onScreen(needs)(one.now) <= beat * 1.001 || one.now === 0.375, `a chip that needs ${needs} ms ends at ${one.now}`)
  }
})

test('it never gets fewer than the least', () => {
  const share = new Share(0.5)
  run(share, 120, (now) => 0.15 * now * now)
  assert.equal(share.now, 0.5)
})

test('a phone that shows 30 pictures a second to save power keeps its sharp picture', () => {
  const share = new Share(0.4)
  assert.deepEqual(run(share, 300, () => 1 / 30).map((s) => +s.toFixed(3)), [1, 0.78, 0.608, 1])
})

test('a phone that slows down for another reason later still gets fewer pixels', () => {
  const share = new Share(0.4)
  run(share, 60, () => 1 / 30)
  assert.equal(share.now, 1)
  run(share, 60, () => 1 / 60)
  assert.equal(share.now, 1)
  run(share, 60, (now) => Math.max(1 / 60, 0.07 * now * now))
  assert.ok(share.now < 0.7, `${share.now}`)
})

test('coming back to the page after a while changes nothing', () => {
  const share = new Share(0.4)
  for (let i = 0; i < 200; i++) assert.equal(share.took(5), false)
  assert.equal(share.now, 1)
})
