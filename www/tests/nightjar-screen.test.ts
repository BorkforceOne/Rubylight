/** The screen readout on /nightjar/: the app's starting bitrates, and what a browser's numbers mean. */
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { androidStartKbps, pixels, refreshRate, startKbps } from '../src/components/nightjar/screen.ts'

test('the start bitrate is the app’s own', () => {
  // In Mbps as the project's tables have them: everywhere else, then Android.
  const cases: [width: number, height: number, rate: number, other: number, android: number][] = [
    [1280, 720, 60, 8.9, 10],
    [1920, 1080, 30, 10, 10],
    [1920, 1080, 60, 20, 20],
    [1920, 1080, 120, 28.3, 28],
    [2560, 1440, 144, 55.1, 62],
    [3440, 1440, 60, 47.8, 51],
    [3840, 2160, 60, 80, 80],
    [3840, 2160, 240, 150, 160],
  ]
  for (const [w, h, rate, other, android] of cases) {
    assert.equal(Math.round(startKbps(w, h, rate) / 100) / 10, other, `${w}x${h} at ${rate}`)
    assert.equal(androidStartKbps(w, h, rate) / 1000, android, `${w}x${h} at ${rate} on Android`)
  }
})

test('pixels come out right with scaling, rounding and zoom', () => {
  assert.deepEqual(pixels(1920, 1080, 1), [1920, 1080])
  assert.deepEqual(pixels(1536, 864, 1.25), [1920, 1080])
  assert.deepEqual(pixels(2560, 1440, 1.5), [3840, 2160])
  assert.deepEqual(pixels(1707, 960, 1.5), [2560, 1440])
  // zoomed to 110 and 150 percent
  assert.deepEqual(pixels(1920, 1080, 1.1), [1920, 1080])
  assert.deepEqual(pixels(3440, 1440, 1.5), [3440, 1440])
  // a phone held upright, with a size not on the list
  assert.deepEqual(pixels(412, 915, 2.625), [2402, 1082])
})

test('the refresh rate ignores late pictures and gives up on too few', () => {
  const steady = (rate: number, n = 60) => Array.from({ length: n }, (_, i) => 1000 / rate + (i % 2 ? 0.1 : -0.1))
  assert.equal(refreshRate(steady(60)), 60)
  assert.equal(refreshRate(steady(143.9)), 144)
  assert.equal(refreshRate([...steady(120), 33, 41, 25, 50]), 120)
  assert.equal(refreshRate(steady(59.94)), 60)
  assert.equal(refreshRate(steady(110)), 110)
  assert.equal(refreshRate(steady(60, 10)), undefined)
})

test('the refresh rate comes out right when a browser rounds its clock to whole milliseconds', () => {
  // Safari and Firefox do that. Every tenth picture is missed here, too.
  for (const rate of [60, 75, 90, 120, 144, 165, 240, 360]) {
    const times = Array.from({ length: 70 }, (_, i) => Math.round((i * 1000) / rate))
    const gaps = (list: number[]) => list.slice(1).map((time, i) => time - (list[i] ?? 0))
    assert.equal(refreshRate(gaps(times)), rate, `${rate} Hz`)
    assert.equal(refreshRate(gaps(times.filter((_, i) => i % 10 !== 9))), rate, `${rate} Hz with missed pictures`)
  }
})
