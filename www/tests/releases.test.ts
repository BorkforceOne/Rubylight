/** The release data: the build and the running server make the same out of GitHub's answers, no broken answer
 *  replaces a good copy, and GitHub is asked rarely. */

import assert from 'node:assert/strict'
import fs from 'node:fs'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { type TestContext, mock, test } from 'node:test'
import refresher from '../deploy/refresh.js'
import { lists, read, write } from '../deploy/releases.js'
import type { Product, Release, Releases } from '../src/data/releases.ts'
import { refresh } from '../tools/releases.mjs'

const sample = JSON.parse(fs.readFileSync(new URL('./releases-sample.json', import.meta.url), 'utf8')) as Record<Product, unknown[]>

/** What the site may show of the sample. */
const wanted: Record<Product, Release[]> = {
  rubylight: [
    {
      tag: 'v8.0.3',
      date: '2027-01-02T18:30:00Z',
      files: [
        { name: 'rubylight-8.0.3-windows-x64.zip', size: 65821672 },
        { name: 'rubylight-setup-8.0.3.exe', size: 67706784 },
        { name: 'VALIDATION.json', size: 26202 },
      ],
    },
    { tag: 'v8.0.1', date: '2026-12-21T17:23:10Z', files: [{ name: 'rubylight-setup-8.0.1.exe', size: 67299144 }] },
    { tag: 'v7.9.10', date: '2027-01-03T08:00:00Z', files: [{ name: 'rubylight-setup-7.9.10.exe', size: 59000000 }] },
    { tag: 'v7.9.9', date: '2026-12-19T10:18:20Z', files: [{ name: 'rubylight-setup-7.9.9.exe', size: 59143888 }] },
    { tag: 'v7.9.8', date: '2026-12-17T15:39:47Z', files: [{ name: 'rubylight-setup-7.9.8.exe', size: 59132808 }] },
    { tag: 'v7.9.7', date: '2026-12-16T15:39:47Z', files: [{ name: 'rubylight-setup-7.9.7.exe', size: 59132807 }] },
  ],
  nightjar: [
    {
      tag: 'v8.0.3',
      date: '2027-01-02T18:00:00Z',
      files: [
        { name: 'com.butterpollo.nightjar_8.0.3_arm-webos44.ipk', size: 13261976 },
        { name: 'com.butterpollo.nightjar_8.0.3_arm.ipk', size: 12945650 },
        { name: 'nightjar-desktop-8.0.3-x86_64.AppImage', size: 28514808 },
        { name: 'nightjar.apk', size: 36372695 },
      ],
    },
  ],
}

const old: Releases = {
  checked: '2026-12-22T15:30:00Z',
  rubylight: [{ tag: 'v8.0.2', date: '2026-12-22T10:34:45Z', files: [{ name: 'rubylight-setup-8.0.2.exe', size: 67706784 }] }],
  nightjar: [{ tag: 'v8.0.2', date: '2026-12-22T10:31:47Z', files: [{ name: 'nightjar.apk', size: 36372695 }] }],
}

/** Answers that must never replace a good copy. */
const broken = { nothing: '', page: '<!doctype html><title>Unicorn!</title>', object: '{"message":"Not Found"}', none: 'null', empty: '[]', half: JSON.stringify(sample.nightjar).slice(0, 700), previews: JSON.stringify(sample.rubylight.slice(0, 1)) }

const productOf = (path: string) => (path === lists.rubylight ? 'rubylight' : 'nightjar') satisfies Product

test('only finished releases, newest version first, at most six, without files for developers', () => {
  assert.deepEqual(read(JSON.stringify(sample.rubylight)), wanted.rubylight)
  assert.deepEqual(read(JSON.stringify(sample.nightjar)), wanted.nightjar)
})

test('an answer without a finished release is refused', () => {
  for (const [name, answer] of Object.entries(broken)) assert.throws(() => read(answer), Error, name)
})

test('the build’s tool writes its files when both answers are sound, and otherwise leaves them alone', async (t) => {
  const folder = fs.mkdtempSync(join(tmpdir(), 'releases-'))
  let answer: (path: string) => string = (path) => JSON.stringify(sample[productOf(path)])
  let agent: string | undefined
  const github = createServer((request, response) => {
    agent = request.headers['user-agent']
    const body = answer(request.url ?? '')
    response.writeHead(body === broken.object ? 403 : 200).end(body)
  }).listen(0, '127.0.0.1')
  await new Promise((done) => github.once('listening', done))
  t.after(() => {
    github.close()
    fs.rmSync(folder, { recursive: true })
  })
  const api = `http://127.0.0.1:${(github.address() as AddressInfo).port}`
  const file = join(folder, 'releases.json')
  const days = join(folder, 'release-dates.json')
  const notOnGitHub = { rubylight: ['2.5.13'], nightjar: [] }
  fs.writeFileSync(days, JSON.stringify({ rubylight: { '8.0.1': '2026-12-20', '7.0.0': '2026-11-29' }, nightjar: {}, notOnGitHub }))

  await refresh(file, days, api)
  const text = fs.readFileSync(file, 'utf8')
  const { checked, ...data } = JSON.parse(text) as Releases
  assert.deepEqual(data, wanted)
  assert.match(checked, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/)
  assert.equal(text, write(Date.parse(checked), wanted))
  assert.equal(agent, 'node', 'a name that says nothing about who asks')

  const dates = fs.readFileSync(days, 'utf8')
  const { rubylight, ...others } = JSON.parse(dates) as Record<Product, Record<string, string>>
  assert.deepEqual(Object.entries(rubylight), [
    ['8.0.3', '2027-01-02'],
    ['8.0.1', '2026-12-21'],
    ['7.9.10', '2027-01-03'],
    ['7.9.9', '2026-12-19'],
    ['7.9.8', '2026-12-17'],
    ['7.9.7', '2026-12-16'],
    ['7.9.6', '2026-12-15'],
    ['7.0.0', '2026-11-29'],
  ], 'also of a version the site no longer offers, and the older ones stay')
  assert.deepEqual(others, { nightjar: { '8.0.3': '2027-01-02' }, notOnGitHub })

  for (const [name, body] of Object.entries(broken)) {
    answer = (path) => (productOf(path) === 'nightjar' ? body : JSON.stringify(sample.rubylight))
    await assert.rejects(refresh(file, days, api), name === 'object' ? /GitHub answered 403 for nightjar/ : Error, name)
    assert.equal(fs.readFileSync(file, 'utf8'), text, name)
    assert.equal(fs.readFileSync(days, 'utf8'), dates, name)
  }
  assert.deepEqual(fs.readdirSync(folder), ['release-dates.json', 'releases.json'])
})

const minute = 60_000
const start = Date.parse('2027-01-02T19:00:00Z')

interface Asked {
  /** Minutes since the start. */
  at: number
  product: Product
  etag: string | undefined
}
interface Reply {
  status: number
  body?: string
  headers?: Record<string, string>
}

/** nginx around deploy/refresh.js, with a clock that can be wound: its shared memory, its files, and a GitHub that answers as told. */
function nginx(t: TestContext, github: (asked: Asked) => Reply) {
  const memory = new Map<string, string>()
  const files = new Map([['/srv/data/releases.json', write(Date.parse(old.checked), old)]])
  const asked: Asked[] = []
  const log: string[] = []
  const own = { existsSync: fs.existsSync, readFileSync: fs.readFileSync }
  const mine = (path: unknown): path is string => typeof path === 'string' && /^\/(srv\/data|dev\/shm\/site)\//.test(path)
  mock.method(fs, 'existsSync', (path: string) => (mine(path) ? files.has(path) : own.existsSync(path)))
  mock.method(fs, 'readFileSync', (path: string, how: 'utf8') => (mine(path) ? files.get(path) : own.readFileSync(path, how)))
  mock.method(fs, 'writeFileSync', (path: string, text: string) => files.set(path, text))
  mock.method(fs, 'renameSync', (from: string, to: string) => {
    files.set(to, files.get(from) ?? '')
    files.delete(from)
  })
  mock.timers.enable({ apis: ['Date'], now: start })
  const now = () => (Date.now() - start) / minute
  Object.assign(globalThis, {
    ngx: {
      WARN: 5,
      log: (_level: number, line: string) => log.push(line),
      shared: { releases: { get: (key: string) => memory.get(key), set: (key: string, value: string) => memory.set(key, value), add: (key: string, value: string) => !memory.has(key) && !!memory.set(key, value) } },
      fetch: async (url: string, { headers }: { headers: Record<string, string> }) => {
        const one: Asked = { at: now(), product: productOf(url.replace('https://api.github.com', '')), etag: headers['If-None-Match'] }
        asked.push(one)
        const { status, body = '', headers: sent } = github(one)
        assert.equal(new Headers(headers).get('accept-encoding'), null, 'nothing may arrive packed')
        return { status, headers: new Headers(sent), text: async () => body }
      },
    },
  })
  t.after(() => {
    mock.reset()
    Reflect.deleteProperty(globalThis, 'ngx')
  })
  return {
    asked,
    log,
    copy: () => files.get('/dev/shm/site/data/releases.json'),
    /** Lets nginx call the handler every 30 seconds for so many minutes. */
    async run(minutes: number) {
      for (let i = 0; i < minutes * 2; i++) {
        await refresher.tick()
        mock.timers.setTime(Date.now() + minute / 2)
      }
    },
  }
}

const gaps = (asked: Asked[], product: Product) => asked.filter((one) => one.product === product).map((one, i, all) => one.at - (all[i - 1]?.at ?? 0))
const busiestHour = (asked: Asked[]) => Math.max(...asked.map((first) => asked.filter((one) => one.at >= first.at && one.at < first.at + 60).length))

test('the server makes the same file as the build, and then only asks whether something changed', async (t) => {
  const server = nginx(t, ({ product, etag }) => (etag ? { status: 304 } : { status: 200, body: JSON.stringify(sample[product]), headers: { etag: `W/"${product}"` } }))
  await server.run(2)
  assert.equal(server.copy(), write(start + minute / 2, wanted))
  await server.run(24 * 60)
  assert.deepEqual(server.asked.slice(0, 2), [
    { at: 0.5, product: 'rubylight', etag: undefined },
    { at: 1, product: 'nightjar', etag: undefined },
  ])
  assert.ok(server.asked.slice(2).every(({ product, etag }) => etag === `W/"${product}"`))
  assert.ok(gaps(server.asked, 'rubylight').slice(1).every((gap) => gap === 30))
  assert.equal(busiestHour(server.asked), 4)
  const { checked, ...data } = JSON.parse(server.copy() ?? '') as Releases
  assert.deepEqual(data, wanted)
  assert.ok(Date.now() - Date.parse(checked) < 32 * minute)
  assert.deepEqual(server.log, [])
})

test('without an answer the copy from the build stays, and the server asks less and less', async (t) => {
  let up = false
  const server = nginx(t, ({ product }) => {
    if (up) return { status: 200, body: JSON.stringify(sample[product]) }
    throw new Error('host not found')
  })
  await server.run(12 * 60)
  assert.equal(server.copy(), undefined)
  assert.deepEqual(gaps(server.asked, 'rubylight').slice(1, 7), [10, 20, 40, 80, 120, 120])
  assert.ok(busiestHour(server.asked) <= 6)
  assert.match(server.log[0] ?? '', /rubylight failed \(host not found\), next try in 10 minutes/)
  up = true
  await server.run(121)
  assert.deepEqual((JSON.parse(server.copy() ?? '') as Releases).nightjar, wanted.nightjar)
})

test('no broken answer replaces a good copy', async (t) => {
  let answer: Reply | undefined
  const server = nginx(t, ({ product }) => answer ?? { status: 200, body: JSON.stringify(sample[product]) })
  await server.run(2)
  const good = server.copy()
  for (const body of Object.values(broken)) {
    answer = { status: 200, body }
    await server.run(4 * 60)
  }
  for (const status of [301, 403, 404, 429, 500, 502]) {
    answer = { status, body: JSON.stringify(sample.nightjar) }
    await server.run(4 * 60)
  }
  assert.equal(server.copy(), good)
})

test('one list still moves on when the other one fails, but the file doesn’t claim both were checked', async (t) => {
  const server = nginx(t, ({ product }) => (product === 'nightjar' ? { status: 500 } : { status: 200, body: JSON.stringify(sample.rubylight) }))
  await server.run(60)
  assert.deepEqual(JSON.parse(server.copy() ?? ''), { checked: old.checked, rubylight: wanted.rubylight, nightjar: old.nightjar })
})

test('when GitHub names a time, the server waits for it', async (t) => {
  const limit = { 'x-ratelimit-remaining': '0', 'x-ratelimit-reset': String((start + 47 * minute) / 1000) }
  const server = nginx(t, ({ at, product }) => {
    if (product === 'rubylight') return at < 47 ? { status: 403, headers: limit } : { status: 200, body: JSON.stringify(sample.rubylight) }
    return { status: 429, headers: { 'retry-after': '7200' } }
  })
  await server.run(4 * 60)
  assert.deepEqual(gaps(server.asked, 'rubylight').slice(0, 3), [0.5, 46.5, 30])
  assert.deepEqual(gaps(server.asked, 'nightjar').slice(0, 2), [1, 120])
})
