/** The still pictures of the paper house have to show what the live picture shows, at the same place in every window. */
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import sharp from 'sharp'
import { frames as made, stylesheet } from '../scene/frames.mjs'
import type { Stop } from '../src/engine/journey.ts'
import { fit } from '../src/engine/lens.ts'
import { stops, usual } from '../src/engine/places.ts'

interface Frame {
  name: string
  stop?: number
  region: [number, number, number, number]
  lights: string[]
  width: number
  less?: number
}
const frames = made as unknown as Frame[]
const at = (path: string) => fileURLToPath(new URL(path, import.meta.url))
const picture = (name: string) => at(`../src/assets/stills/${name}.avif`)
const stage = JSON.parse(readFileSync(at('../public/world/stage.json'), 'utf8'))

test('the stylesheet belongs to the views of now', () => {
  assert.equal(readFileSync(at('../src/components/home/stills.css'), 'utf8'), stylesheet(), 'run scene/stills.mjs again')
})

test('every still picture is there, in the shape its view has now', async () => {
  for (const { name, region: [left, right, bottom, top], lights, width, less } of frames) {
    for (const light of lights) {
      for (const [file, wide] of [[`${name}-${light}`, width], ...(less ? [[`${name}-${light}-less`, less]] : [])] as [string, number][]) {
        assert.ok(existsSync(picture(file)), `${file} is missing`)
        const { width: w = 0, height: h = 0 } = await sharp(picture(file)).metadata()
        assert.equal(w, wide, file)
        assert.ok(Math.abs(h / w - (top - bottom) / (right - left)) < 2 / w, `${file} was taken from another view`)
      }
    }
  }
})

/** Where the stylesheet puts a point of the picture, as shares of a window: the same sum as in its first rule. */
function placed(frame: Frame, shape: string, [w, h]: [number, number], [x, y]: [number, number]): [number, number] {
  const rules = stylesheet().split('@media')[shape === 'wide' ? 0 : 1] as string
  const line = rules.split('\n').find((text) => text.includes(`.still.${frame.name} `)) as string
  const of = (name: string) => Number(line.match(new RegExp(`--${name}: ([-\\d.]+);`))?.[1])
  const s = Math.min((of('a') * w) / 100, (of('b') * h) / 100)
  const [left, , bottom] = frame.region
  return [((of('x') * w) / 100 - of('l') * s + (x - left) * s) / w, ((of('y') * h) / 100 - of('d') * s + (y - bottom) * s) / h]
}

test('a still picture lies where the live one has the same things', () => {
  for (const [shape, windows] of [['wide', [[1440, 900], [1920, 1080], [1024, 768], [844, 390], [3440, 1440]]], ['tall', [[390, 372], [768, 573], [360, 358]]]] as [string, [number, number][]][]) {
    for (const [w, h] of windows) {
      const all = stops(stage, h / w, shape === 'tall')
      for (const frame of frames.filter(({ name, stop }) => stop !== undefined && !name.includes(shape === 'wide' ? 'tall' : 'wide'))) {
        const { view, area } = all[frame.stop as number] as Stop
        const lens = fit(view, area, h / w)
        for (const [x, y] of [[0.2, 0.3], [0.7, 0.8]] as [number, number][]) {
          const point: [number, number] = [lens.x + (x - 0.5) * lens.span, lens.y + (y - 0.5) * lens.span * (h / w)]
          const [px, py] = placed(frame, shape, [w, h], point)
          assert.ok(Math.abs(px - x) * w < 0.5 && Math.abs(py - y) * h < 0.5, `${frame.name} in a window of ${w} × ${h}`)
        }
      }
    }
  }
})

test('the moon keeps its place beside the house in every wide window', () => {
  const house = (aspect: number) => {
    const { view, area, moon } = stops(stage, aspect, false)[1] as Stop
    const lens = fit(view, area, aspect)
    return moon && [lens.x + (moon[0] - 0.5) * lens.span, lens.y + (moon[1] - 0.5) * lens.span * aspect, moon[2] * lens.span]
  }
  const there = house(usual.wide) as number[]
  for (const aspect of [0.42, 0.5625, 0.75, 0.98]) house(aspect)?.forEach((value, i) => assert.ok(Math.abs(value - (there[i] as number)) < 1e-9, `${aspect}`))
})
