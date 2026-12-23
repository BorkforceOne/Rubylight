/** /play/: the delay, the blind test, Frame Warp's turned picture, and the autopilot that drives until somebody takes over. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Delay } from '../src/engine/delay.ts'
import { Drive, edge } from '../src/engine/drive.ts'
import type { Camera } from '../src/engine/game.ts'
import { type Vec3, dice, dot } from '../src/engine/math.ts'
import { turn, within } from '../src/engine/warp.ts'
import { Blind, type Side, levels } from '../src/scripts/play/blind.ts'

const other = (side: Side): Side => (side === 'a' ? 'b' : 'a')

test('the car gets what the hands did a moment ago', () => {
  const line = new Delay(500)
  assert.deepEqual(line.read(0), [])
  for (let at = 0; at <= 2000; at += 10) line.add(at, [at, -at])
  assert.deepEqual(line.read(2000), [2000, -2000])
  assert.deepEqual(line.read(1840), [1840, -1840])
  // between two pictures it is a mix of both
  assert.deepEqual(line.read(1845), [1845, -1845])
  // in the future nothing has happened yet, and what is long gone is the oldest it still knows
  assert.deepEqual(line.read(9000), [2000, -2000])
  assert.ok((line.read(0)[0] ?? 0) <= 1500)
})

test('whoever always finds the late one gets to the smallest delay', () => {
  const blind = new Blind(dice(3))
  let asked = 0
  while (!blind.done) {
    assert.ok(blind.level > 0)
    assert.equal(blind.answer(blind.late), true)
    asked++
  }
  assert.equal(asked, 2 + 4 * 2)
  assert.deepEqual(blind.result, { felt: levels.at(-1), missed: null })
})

test('one mistake is forgiven, the second one ends the test', () => {
  const none = new Blind(dice(5))
  assert.equal(none.answer(other(none.late)), false)
  assert.equal(none.done, false)
  assert.equal(none.level, levels[0])
  none.answer(other(none.late))
  assert.equal(none.done, true)
  assert.deepEqual(none.result, { felt: null, missed: levels[0] })

  const some = new Blind(dice(7))
  some.answer(some.late)
  some.answer(some.late)
  some.answer(some.late)
  assert.equal(some.half, true)
  // the mistake takes away the first half, so 75 ms has to be found twice again
  some.answer(other(some.late))
  assert.equal(some.half, false)
  some.answer(some.late)
  assert.equal(some.level, 75)
  some.answer(some.late)
  assert.equal(some.level, 50)
  some.answer(other(some.late))
  assert.deepEqual([some.done, some.result], [true, { felt: 75, missed: 50 }])
})

test('guessing rarely gets anybody to 50 ms', () => {
  const chance = dice(11)
  let lucky = 0
  for (let i = 0; i < 4000; i++) {
    const blind = new Blind(chance)
    while (!blind.done) blind.answer(chance() < 0.5 ? 'a' : 'b')
    if ((blind.result.felt ?? 999) <= 50) lucky++
  }
  assert.ok(lucky / 4000 < 0.1, `${lucky} of 4000`)
})

/** A camera that looks `yaw` to the right and a little down. */
function camera(yaw: number, shift: number): Camera {
  const [c, s, cp, sp] = [Math.cos(yaw), Math.sin(yaw), Math.cos(-0.1), Math.sin(-0.1)]
  return { right: [c, -s, 0], up: [-s * sp, -c * sp, cp], ahead: [s * cp, c * cp, sp], reach: [1.1, 0.62], shift }
}
/** Where a direction shows in its window, from -1 to 1. */
function place({ right, up, ahead, reach: [wide, high], shift }: Camera, way: Vec3): [number, number] {
  const deep = dot(way, ahead)
  return [dot(way, right) / deep / wide + shift, dot(way, up) / deep / high]
}

test('the turned picture shows everything where the turned camera would see it', () => {
  for (const shift of [0, 0.36]) {
    for (const angle of [0, 0.08, -0.21]) {
      const taken = camera(0.3, shift)
      const now = camera(0.3 + angle, shift)
      const m = turn(taken, angle)
      for (const way of [[0.3, 1, 0], [0.1, 1, 0.2], [0.7, 1, -0.3]] as Vec3[]) {
        const [x, y] = place(now, way)
        const [a, b, w] = [0, 1, 2].map((r) => (m[r] ?? 0) * x + (m[3 + r] ?? 0) * y + (m[6 + r] ?? 0)) as [number, number, number]
        const [px, py] = place(taken, way)
        assert.ok(Math.abs(a / w - px) < 1e-9 && Math.abs(b / w - py) < 1e-9, `shift ${shift}, angle ${angle}`)
      }
    }
  }
})

test('a picture never moves further than the app lets it', () => {
  const taken = camera(0, 0)
  assert.equal(within(taken, 0.05), 0.05)
  for (const wish of [2, -2]) {
    const m = turn({ ...taken, up: [0, 0, 1], ahead: [0, 1, 0] }, within(taken, wish))
    // the middle of the window, as a share of the picture's width
    assert.ok(Math.abs(Math.abs((m[6] ?? 0) / (m[8] ?? 1) / 2) - 0.15) < 1e-9)
  }
})

test('the autopilot drives for ten minutes without touching anybody', () => {
  const drive = new Drive()
  for (let i = 0; i < 60 * 600; i++) {
    drive.step(1 / 60, null)
    assert.ok(Math.abs(drive.x) < edge)
  }
  assert.equal(drive.hits, 0)
  assert.ok(drive.passed > 60, `${drive.passed} passed`)
})
