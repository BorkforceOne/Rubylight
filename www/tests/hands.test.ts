/** Which controller counts at the wheel when there are several. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { controller } from '../src/scripts/hands.ts'

const pad = (index: number, { stick = 0, pressed = false, mapping = 'standard', connected = true } = {}) =>
  ({ index, mapping, connected, axes: [stick, 0, 0, 0], buttons: [{ pressed: false }, { pressed }] }) as unknown as Gamepad
/** The function remembers what was used last, as it does on the page, so every test has numbers of its own. */
const chosen = (...pads: (Gamepad | null)[]) => controller(pads)?.index

test('the one that was used last counts, not the first', () => {
  assert.equal(chosen(), undefined)
  assert.equal(chosen(null, pad(0), pad(1)), 0)
  assert.equal(chosen(null, pad(0), pad(1, { pressed: true })), 1)
  assert.equal(chosen(null, pad(0), pad(1)), 1, 'also after it was let go')
  assert.equal(chosen(null, pad(0, { stick: -0.6 }), pad(1)), 0)
  assert.equal(chosen(null, pad(0, { stick: -0.6 }), pad(1, { pressed: true })), 1, 'while the other one is still held')
})

test('a stick that hangs to one side leaves room for another controller', () => {
  const hangs = pad(2, { stick: 1 })
  assert.equal(chosen(hangs, pad(3)), 2)
  assert.equal(chosen(hangs, pad(3, { stick: 0.5 })), 3)
  assert.equal(chosen(hangs, pad(3)), 3)
})

test('what only pretends to be a controller never counts', () => {
  const keyboard = pad(4, { stick: -1, mapping: '' })
  assert.equal(chosen(keyboard), undefined)
  assert.equal(chosen(keyboard, pad(5)), 5)
})

test('when the one in use is gone, another one takes its place', () => {
  assert.equal(chosen(pad(6), pad(7, { pressed: true })), 7)
  assert.equal(chosen(pad(6), pad(7, { connected: false })), 6)
  assert.equal(chosen(pad(6), null), 6)
  assert.equal(chosen(null, null), undefined)
})
