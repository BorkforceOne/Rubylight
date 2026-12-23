/** The controller studio's arithmetic against the values the app's own tests check
 *  (client/protocol/policy/src/controller/deadzone.rs and client/protocol/desktop-media/src/gamepad/tests.rs). */
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { type App, corners, familyOf, initial, nameOf, type Point, Rate, Reach, Rest, ranges, response, stick, trigger } from '../src/lib/pad.ts'

const near = (got: Point, want: Point) => {
  assert.ok(Math.abs(got[0] - want[0]) < 1e-6 && Math.abs(got[1] - want[1]) < 1e-6, `${got} is not ${want}`)
}
const zones = (inner: number, outer = 0) => ({ inner, outer })

test('Android passes the stick on as it is outside the dead zone', () => {
  near(stick('android', 0.05, 0.05, zones(10)), [0, 0])
  near(stick('android', 0.06, 0.08, zones(10)), [0, 0])
  near(stick('android', 0.3, 0.4, zones(10)), [0.3, 0.4])
})

test('a negative dead zone on Android lifts small movements and keeps their direction', () => {
  near(stick('android', 0.1, 0, zones(-20)), [0.28, 0])
  near(stick('android', 0.06, -0.08, zones(-10)), [0.6 * 0.19, -0.8 * 0.19])
  near(stick('android', 0, 1, zones(-20)), [0, 1])
  near(stick('android', -1, 0, zones(-20)), [-1, 0])
  for (const inner of [0, -5, -20]) near(stick('android', 0.01, 0, zones(inner)), [0, 0])
  near(stick('android', 0.02, 0.5, zones(0)), [0.02, 0.5])
})

test('both dead zones on Android stretch what lies between them', () => {
  near(stick('android', 0.1, 0, zones(10, 20)), [0, 0])
  near(stick('android', 0.45, 0, zones(10, 20)), [0.5, 0])
  near(stick('android', 0.48, 0.64, zones(10, 20)), [0.6, 0.8])
  near(stick('android', 0.6, 0, zones(60, 50)), [0, 0])
  near(stick('android', 0.42, 0.56, zones(60, 50)), [0.6, 0.8])
  near(stick('android', 0.01, 0, zones(-20, 20)), [0, 0])
  near(stick('android', 0.08, 0, zones(-20, 20)), [0.28, 0])
  near(stick('android', 0.4, 0, zones(-20, 20)), [0.6, 0])
  near(stick('android', 0.48, -0.64, zones(-20, 20)), [0.6, -0.8])
  near(stick('android', 0.99, 0, zones(-20, 20)), [1, 0])
})

test('everywhere else the travel between the dead zones is stretched', () => {
  near(stick('other', 0.25, -0.5, zones(0)), [0.25, -0.5])
  near(stick('other', 0.1, 0, zones(10, 20)), [0, 0])
  near(stick('other', 0.45, 0, zones(10, 20)), [0.5, 0])
  near(stick('other', 0.8, 0, zones(10, 20)), [1, 0])
  near(stick('other', 0.51, 0, zones(50, 50)), [1, 0])
  assert.ok(Math.abs(response('other', 0.575, zones(15)) - 0.5) < 1e-6)
  assert.equal(response('other', 0.15, zones(15)), 0)
  assert.equal(response('other', 1, zones(15)), 1)
})

test('triggers arrive as in the app', () => {
  assert.equal(trigger('other', 3300 / 32767, 0), 25)
  assert.equal(trigger('other', 3276 / 32767, 10), 0)
  assert.equal(trigger('other', 3400 / 32767, 10), 1)
  assert.equal(trigger('other', 19660 / 32767, 20), 127)
  assert.equal(trigger('other', 1, 10), 255)
  assert.equal(trigger('other', -1, 0), 0)
  assert.equal(trigger('android', 0.02, 2), 0)
  assert.equal(trigger('android', 0.05, 2), 12)
  assert.equal(trigger('android', 0.29, 30), 0)
  assert.equal(trigger('android', 0.31, 30), 79)
  assert.equal(trigger('android', 1.05, 0), 255)
})

test('the drawn corners lie on the response, for every setting the app allows', () => {
  for (const app of ['android', 'other'] as const satisfies App[]) {
    const [least, most] = ranges[app].inner
    for (let inner = least; inner <= most; inner += 5) {
      for (const outer of [0, 5, 20, 50]) {
        const line = corners(app, zones(inner, outer))
        assert.deepEqual([line[0], line.at(-1)], [[0, 0], [1, 1]])
        for (let i = 1; i < line.length; i++) {
          const [x0, y0] = line[i - 1] as Point
          const [x1, y1] = line[i] as Point
          assert.ok(x1 >= x0 && y1 >= y0, 'it never falls')
          if (x1 - x0 < 1e-9) continue
          const middle = (x0 + x1) / 2
          const drawn = (y0 + y1) / 2
          assert.ok(Math.abs(response(app, middle, zones(inner, outer)) - drawn) < 1e-6, `${app} ${inner}/${outer} at ${middle}`)
        }
      }
    }
  }
})

test('new installations start inside the ranges', () => {
  for (const app of ['android', 'other'] as const satisfies App[]) {
    for (const key of ['inner', 'outer', 'trigger'] as const) {
      const [least, most] = ranges[app][key]
      assert.ok(initial[app][key] >= least && initial[app][key] <= most)
    }
  }
})

test('names come from the browser, without its notes', () => {
  assert.deepEqual(nameOf('DualSense Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)'), { name: 'DualSense Wireless Controller', vendor: '054c' })
  assert.deepEqual(nameOf('Xbox 360 Controller (XInput STANDARD GAMEPAD)'), { name: 'Xbox 360 Controller' })
  assert.deepEqual(nameOf('8BitDo Pro (2) (Vendor: 2dc8 Product: 6006)'), { name: '8BitDo Pro (2)', vendor: '2dc8' })
  assert.deepEqual(nameOf('54c-ce6-Wireless Controller'), { name: 'Wireless Controller', vendor: '054c' })
  assert.deepEqual(nameOf('045e-028e-Microsoft X-Box 360 pad'), { name: 'Microsoft X-Box 360 pad', vendor: '045e' })
  assert.deepEqual(nameOf('Pro Controller Extended Gamepad'), { name: 'Pro Controller Extended Gamepad' })
  assert.deepEqual(nameOf('xinput'), { name: 'xinput' })
  assert.deepEqual(nameOf(''), { name: '' })
})

test('the family follows from maker or name, and stays open otherwise', () => {
  assert.equal(familyOf('DualSense Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)'), 'playstation')
  assert.equal(familyOf('Xbox 360 Controller (XInput STANDARD GAMEPAD)'), 'xbox')
  assert.equal(familyOf('045e-0b13-Xbox Wireless Controller'), 'xbox')
  assert.equal(familyOf('Pro Controller (STANDARD GAMEPAD Vendor: 057e Product: 2009)'), 'nintendo')
  assert.equal(familyOf('8BitDo Ultimate (Vendor: 2dc8 Product: 3106)'), undefined)
})

test('a stick turned once around knows its reach in every direction', () => {
  const reach = new Reach()
  reach.add(0.2, 0.1)
  assert.equal(reach.seen, 0)
  // A worn stick that gets only 93 % far to the left.
  const turn = (from: number, to: number) => {
    for (let a = from; a <= to; a += 17) {
      const angle = (a / 180) * Math.PI
      const tilt = Math.cos(angle) < -0.7 ? 0.93 : 1
      reach.add(Math.cos(angle) * tilt, Math.sin(angle) * tilt)
    }
  }
  turn(0, 180)
  assert.ok(reach.seen > 0.45 && reach.seen < 0.6)
  assert.equal(reach.least, undefined)
  turn(180, 400)
  assert.equal(reach.seen, 1)
  assert.ok(Math.abs((reach.least ?? 0) - 0.93) < 1e-3)
  reach.clear()
  assert.equal(reach.seen, 0)
})

test('the rate counts readings while something moves and leaves pauses out', () => {
  const rate = new Rate()
  let now = 5000
  let done = 0
  for (let i = 0; i < 300; i++) {
    if (rate.add(now)) done++
    if (rate.add(now)) done++ // the same reading, looked at twice
    now += i === 100 ? 900 : 8
  }
  assert.equal(done, 2)
  assert.equal(rate.perSecond, 125)
})

test('a stick at rest says how far off the middle it stands', () => {
  const rest = new Rest()
  let now = 0
  for (let i = 0; i < 60; i++) rest.add(0.8 - i * 0.01, 0, (now += 16))
  assert.equal(rest.tilt, undefined)
  for (let i = 0; i < 60; i++) rest.add(0.03, 0.04, (now += 16))
  assert.ok(Math.abs((rest.tilt ?? 0) - 0.05) < 1e-6)
})
