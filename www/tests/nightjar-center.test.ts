/** The Control Center on /nightjar/ is the app's: its words, its icons, the tiles of its row, what the strip for the picture
 *  sets and what stands on which page are read from the app's own files here. When the app changes, this test says what the
 *  picture has to learn. */
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { test } from 'node:test'
import { areas, icons, left, right, say, settings, type Word } from '../src/components/nightjar/center/app.ts'
import { first, rate, rates } from '../src/components/nightjar/center/rates.ts'
import { words } from '../src/components/nightjar/text.ts'

/** A file of the app, with the line ends it has here: a checkout on Windows may give it others. */
const app = (path: string) => readFileSync(new URL(`../../client/${path}`, import.meta.url), 'utf8').replaceAll('\r\n', '\n')
const res = 'app/src/main/res'

/** What stands between two pieces of the app's source. */
const between = (text: string, from: string, to: string) => {
  const start = text.indexOf(from) + from.length
  const end = text.indexOf(to, start)
  assert.ok(start >= from.length && end > start, `the app has no “${from} … ${to}” any more`)
  return text.slice(start, end)
}

/** <string name="native_on">On</string>, as people read it. The items of an array are name[0], name[1], … */
const strings = (folder: string) => {
  const found = new Map<string, string>()
  const place = new URL(`../../client/${res}/${folder}/`, import.meta.url)
  const read = (value: string) =>
    value
      .replace(/\\(['"])/g, '$1')
      .replaceAll('&amp;', '&')
      .replace(/\s+/g, ' ')
      .trim()
  for (const file of readdirSync(place)) {
    const xml = readFileSync(new URL(file, place), 'utf8')
    for (const [, name = '', value = ''] of xml.matchAll(/<string name="([^"]+)"[^>]*>([\s\S]*?)<\/string>/g)) found.set(name, read(value))
    for (const [, name = '', items = ''] of xml.matchAll(/<string-array name="([^"]+)"[^>]*>([\s\S]*?)<\/string-array>/g)) {
      const values = [...items.matchAll(/<item>([\s\S]*?)<\/item>/g)]
      values.forEach(([, value = ''], i) => found.set(`${name}[${i}]`, read(value)))
    }
  }
  return found
}
const said = { en: strings('values'), de: strings('values-de') }
/** The computer's app has one table: ["Undo", "Rückgängig"] */
const table = new Map<string, string>(
  app('protocol/desktop-config/src/strings/de.jsonl')
    .split('\n')
    .filter(Boolean)
    .map((line) => JSON.parse(line)),
)

const policy = app('protocol/policy/src/control_center.rs')
const menu = app('protocol/desktop-ui/src/stream_menu.rs')
const strip = app('protocol/desktop/src/app/control_center/tuning.rs')
/** pub const PICTURE: &str = "picture"; */
const constants = (source: string) => new Map([...source.matchAll(/\bconst (\w+): &str = "(\w+)";/g)].map(([, name = '', id = '']) => [name, id]))

const row = [...left, ...right]
/** What the row and the strip say. They're drawn as on a computer. */
const low: Word[] = [
  ...row.flatMap(({ name, tells }) => (tells ? [name, tells] : [name])),
  ...settings.flatMap(({ name, values = [] }) => [name, ...values.map((value) => value.name)]),
]
const every: Word[] = [
  ...Object.values(say),
  ...low,
  ...areas.flatMap(({ name, tiles, slider, note, rows = [] }) => [
    name,
    ...tiles.map((tile) => tile.name),
    ...(slider ? [slider.name] : []),
    ...(note ? [note.title, note.text] : []),
    ...rows.map((line) => line.name),
  ]),
]

test('every word in the menu is the app’s own, in both languages', () => {
  /** How many seconds are ready, and how full the battery is. */
  const numbers: Record<string, string> = { stream_dvr_buffered: '60', control_center_battery: '76' }
  for (const [id, en, de] of every) {
    if (id === null) continue
    const filled = (text: string | undefined) => text?.replace('%1$d', numbers[id] ?? '%1$d').replaceAll('%%', '%')
    assert.equal(en, filled(said.en.get(id)), `${id} in English`)
    assert.equal(de, filled(said.de.get(id)), `${id} in German`)
  }
})

test('the row and the strip speak as on a computer', () => {
  /** The game the demo streams stands where the app puts a name. */
  const own = (text: string) => table.get(text) ?? table.get(text.replace('Racing Game', '{}'))?.replace('{}', 'Racing Game')
  /** Android says these in words of its own. */
  const android = ['stream_screenshot_saved', 'stream_clipboard_sent']
  for (const [id, en, de] of [...every.filter(([name]) => name === null), ...low]) {
    if (id === null || !android.includes(id)) assert.equal(de, own(en), en)
  }
})

test('every icon is the app’s own', () => {
  for (const [name, path] of Object.entries(icons)) {
    const own = [...app(`${res}/drawable/ic_${name}.xml`).matchAll(/android:pathData="([^"]+)"/g)].map(([, d = '']) => d).join(' ')
    assert.equal(path.replace(/\s+/g, ' ').trim(), own.replace(/\s+/g, ' ').trim(), name)
  }
})

test('the row has the app’s tiles around Return to stream, in its order, and gives them up in the same one', () => {
  const body = between(menu, 'pub fn row<', '\n}')
  const names = constants(menu)
  /** `tile("overlay", 2)` or `Item { yields: 3, ..Item::new(SCREENSHOT, …) }`: which tile, and how soon it goes. */
  const read = (entry: string) => {
    // one with a name was made further up; of two that stand for each other, a computer has the last
    const made = /^\w+$/.test(entry) ? between(body, `let ${entry} = `, ';\n') : entry
    const [, id, yields] = [...made.matchAll(/tile\("(\w+)", (\d)\)/g)].at(-1) ?? []
    if (id) return [id, Number(yields)]
    return [names.get(/Item::new\(\s*(\w+),/.exec(made)?.[1] ?? ''), Number(/yields: (\d)/.exec(made)?.[1] ?? 0)]
  }
  const own = (tiles: typeof row) => tiles.map(({ id, yields = 0 }) => [id, yields])

  const automatic = between(body, 'let (left, mut right) = if prefs.automatic {', '} else {')
  assert.match(automatic, /\(defaults\.into_iter\(\)\.flatten\(\)\.collect\(\), right\)\s*$/)
  const before = between(body, 'let defaults = [', '];').split(',\n').map((entry) => entry.trim())
  assert.deepEqual(own(left), before.filter(Boolean).map(read))

  // More and the ways out follow either layout. Ignore the custom pins between those two sections.
  const shared = between(body, '(pins, right)\n    };', '    Row {')
  const additions = /right = vec!\[(\w+)\]|right\.(?:push|extend)\((tile\([^)]*\)|\w+)\)/g
  const after = [...(automatic + shared).matchAll(additions)].map(([, begins, next]) => begins ?? next ?? '')
  assert.deepEqual(own(right.slice(0, after.length)), after.map(read))
  assert.match(shared, /right\.push\(more\);\s*right\.extend\(\s*dock\.footer\s*\.iter\(\)/, 'More precedes the ways out')
  assert.doesNotMatch(shared.slice(shared.indexOf('dock.footer')), /right\./, 'the ways out come last')
  // closing the game alone is only there where the PC offers it
  const ways = between(policy, 'FOOTER: [&str; 3] = [', ']').match(/\w+/g)?.filter((id) => id !== 'close_game')
  assert.deepEqual(own(right.slice(after.length)), ways?.map((id) => [id, 0]))
})

test('the strip sets what the app’s does, one after the other and with the same values', () => {
  const names = constants(strip)
  const offered = [...between(strip, 'pub(super) fn settings(', '\n}').matchAll(/([A-Z_]+),\s*tr\("([^"]+)"\)/g)]
  assert.deepEqual(
    settings.map(({ id, name }) => [id, name[1]]),
    offered.map(([, name = '', label]) => [names.get(name), label]),
  )
  const values = (id: string) => settings.find((setting) => setting.id === id)?.values ?? []
  assert.deepEqual(
    values('scaling').map(({ id }) => `VideoScaling::${id}`),
    between(strip, 'const SCALINGS: [config::VideoScaling; 4] = [', '];').match(/VideoScaling::\w+/g)?.map((name) => name.replace(/\w+$/, (value) => value.toLowerCase())),
  )
  const sources = [...between(app('protocol/desktop-ui/src/ui/frame_generation.rs'), 'fn source_text(', '\n}').matchAll(/Source::(\w+) => tr\("([^"]+)"\)/g)]
  assert.deepEqual(
    values('frame_generation').map(({ id, name }) => [id, name[1]]),
    sources.map(([, id, label]) => [id?.toLowerCase(), label]),
  )
})

test('the bitrate stops where the app’s slider does', () => {
  const widgets = app('protocol/desktop-ui/src/stream_overlay_widgets.rs')
  const kbps = (number = '') => Number(number.replaceAll('_', ''))
  let at = kbps(between(widgets, 'const MIN_KBPS: u32 = ', ';'))
  const own = [at]
  for (const [, top, step] of between(widgets, '\nconst SEGMENTS: [(u32, u32); 8] = [', '];').matchAll(/\(([\d_]+), ([\d_]+)\)/g)) {
    while (at < kbps(top)) own.push((at += kbps(step)))
  }
  assert.deepEqual(rates.map((mbps) => mbps * 1000), own)
  const last = rates.length - 1
  assert.deepEqual([rate(first, 'en'), rate(0, 'en'), rate(0, 'de'), rate(last, 'de')], ['80 Mbps', '0.5 Mbps', '0,5 Mbps', '2000 Mbps'])
})

test('the nine areas under More are the app’s, in its order and with its icons', () => {
  const order = /ALL[^=]*=\s*\[([^\]]+)\]/
    .exec(policy)?.[1]
    ?.split(',')
    .map((name) => name.replace(/.*::/, '').trim().toLowerCase())
    .filter(Boolean)
  assert.deepEqual(
    areas.map(({ id }) => id),
    order,
  )
  const modules = app('app/src/main/java/com/limelight/ui/ControlCenterModules.java')
  for (const { id, icon } of areas) {
    const drawn = new RegExp(`case ControlCenterModel\\.${id.toUpperCase()}: return R\\.drawable\\.ic_(\\w+);`).exec(modules)
    assert.equal(icon, (drawn ?? /default: return R\.drawable\.ic_(\w+);/.exec(modules))?.[1], id)
  }
  for (const lang of ['en', 'de'] as const) assert.equal(words[lang].center.sections.length, areas.length)
})

test('every tile and line stands on the page the app puts it on', () => {
  // "keyboard" | "overlay" => { Module::Quick }, and the extras: id: "record", module: Module::Clips
  const parts = [between(policy, 'pub fn module_of', '\n}'), between(policy, 'pub const EXTRAS', '];')]
  const page = (action: string) =>
    parts
      .map((part) => part.split(`"${action}"`)[1])
      .map((after) => after && /Module::(\w+)/.exec(after)?.[1]?.toLowerCase())
      .find(Boolean)
  for (const { id, tiles, slider, rows = [] } of areas) {
    for (const entry of [...tiles, ...rows, ...(slider ? [slider] : [])]) assert.equal(page(entry.id), id, entry.id)
  }
  // the bitrate has one control on its page: the slider
  assert.equal(areas.find(({ id }) => id === 'picture')?.slider?.id, 'rate_change')
  assert.equal(areas.flatMap(({ tiles }) => tiles).filter(({ id }) => id === 'rate_change' || id === 'bitrate').length, 0)
})

test('the focus never goes to a tile alone that a narrower window takes out of the row', () => {
  const [drawn = '', does = ''] = ['Menu.astro', 'center.ts'].map((file) => readFileSync(new URL(`../src/components/nightjar/center/${file}`, import.meta.url), 'utf8'))
  const gone = [...drawn.matchAll(/([^{}]*)\{\s*display: none;\s*\}/g)].flatMap(([, where = '']) => [...where.matchAll(/data-tile='(\w+)'/g)].map(([, id = '']) => id))
  assert.ok(gone.includes('pc_keyboard'))
  for (const id of gone) assert.ok(!does.includes(`tile('${id}').focus(`), id)
})

test('a tile has the name and the controller button the app gives it', () => {
  const grid = [...app('protocol/policy/src/stream_menu.rs').matchAll(/\bgrid\(\s*"(\w+)",\s*(?:None|Some\(Hotkey::(\w+)\)),\s*l\("\w+", "([^"]+)"\)/g)]
  assert.ok(grid.length > 15)
  const listed = areas.flatMap(({ tiles, rows = [] }) => [...tiles, ...rows])
  const seen: (string | undefined)[] = []
  for (const [, id, button, name] of grid) {
    for (const tile of row.filter((other) => other.id === id)) assert.equal(tile.name[1], name, id)
    for (const tile of listed.filter((other) => other.id === id)) {
      assert.deepEqual([tile.name[1], tile.key], [name, button?.toUpperCase()], id)
      seen.push(tile.key)
    }
  }
  assert.ok(seen.length > 12)
  assert.deepEqual(seen.filter(Boolean).sort(), ['LB', 'RB', 'X', 'Y'])
})
