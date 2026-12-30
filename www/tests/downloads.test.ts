/** The download pages: the right file for every device, honest about files a release came without, a page that only
 *  believes a sound answer from the server, and words that keep to what the site promises. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { downloadText } from '../src/components/downloads/download-text.ts'
import { pcText } from '../src/components/downloads/pc-text.ts'
import { type FileKey, type Releases, checksum, checksums, forApple, names, pick, productOf, releases, source, version } from '../src/data/releases.ts'
import { compare, day, newer, read } from '../src/lib/releases.ts'
import { visitor } from '../src/lib/visitor.ts'

const keys = Object.keys(names) as FileKey[]
const release = (tag: string, ...files: string[]) => ({ tag, date: '2026-12-24T10:00:00Z', files: files.map((name) => ({ name, size: 21_400_000 })) })

test('the copy from the build has every required file', () => {
  const missing = keys.filter((key) => !pick(releases, key))
  assert.deepEqual(missing.filter((key) => key !== 'tvos' && key !== 'macHost'), [])
})

test('the Mac host appears with its image and only links a matching checksum', () => {
  const name = 'rubylight-9.1.2-macos-arm64.dmg'
  const from = { ...releases, rubylight: [release('v9.1.2', name + '.sha256')] }
  assert.equal(pick(from, 'macHost'), undefined)
  from.rubylight = [release('v9.1.2', name), release('v9.1.1', name + '.sha256')]
  const found = pick(from, 'macHost')
  assert.ok(found)
  assert.equal(found.url, 'https://github.com/RamazanKara/Rubylight/releases/download/v9.1.2/' + name)
  assert.equal(checksum(found), undefined)
  found.release.files.push({ name: name + '.sha256', size: 96 })
  assert.equal(checksum(found), found.url + '.sha256')
})

test('every file’s address leads to the release it was found in', () => {
  for (const key of keys) {
    const found = pick(releases, key)
    if (!found) continue
    assert.ok(found.url.startsWith('https://github.com/RamazanKara/'), found.url)
    assert.ok(found.url.endsWith(`/releases/download/${found.release.tag}/${found.file.name}`), found.url)
    assert.equal(found.url.includes('/Rubylight/'), productOf(key) === 'rubylight')
  }
})

test('a release without a file falls back to the last one that has it, and says so', () => {
  const from: Releases = {
    checked: '2026-12-24T12:00:00Z',
    rubylight: [release('v8.0.3', 'rubylight-setup-8.0.3.exe')],
    nightjar: [release('v8.0.3', 'nightjar.apk'), release('v8.0.2', 'nightjar.apk'), release('v8.0.1', 'nightjar.apk', 'nightjar-desktop-8.0.1-macos-universal.dmg')],
  }
  const mac = pick(from, 'mac')
  assert.equal(mac && version(mac.release), '8.0.1')
  assert.equal(mac?.latest, false)
  assert.equal(pick(from, 'android')?.latest, true)
  assert.equal(pick(from, 'tvos'), undefined)
})

test('checksums and source code belong to the same release', () => {
  const [host, client] = [releases.rubylight[0], releases.nightjar[0]]
  assert.ok(host && client)
  assert.equal(checksums('rubylight', host), `https://github.com/RamazanKara/Rubylight/releases/download/${host.tag}/SHA256SUMS`)
  assert.equal(checksums('nightjar', client), `https://github.com/RamazanKara/nightjar/releases/download/${client.tag}/SHA256SUMS-${version(client)}.txt`)
  assert.equal(source('nightjar', client), `https://github.com/RamazanKara/nightjar/tree/${client.tag}`)
})

test('packages for Apple devices have a list of their own since 8.0.2', () => {
  const list = (tag: string) => checksums('nightjar', release(tag), true).split('/').at(-1)
  assert.equal(list('v7.9.7'), 'SHA256SUMS-7.9.7.txt')
  assert.equal(list('v8.0.1'), 'SHA256SUMS-8.0.1.txt')
  assert.equal(list('v8.0.2'), 'SHA256SUMS-8.0.2-apple.txt')
  assert.equal(list('v8.0.10'), 'SHA256SUMS-8.0.10-apple.txt')
  assert.equal(list('v10.0.0'), 'SHA256SUMS-10.0.0-apple.txt')
  assert.deepEqual(keys.filter(forApple), ['mac', 'ios', 'tvos'])
})

test('the server’s answer is read only when it is whole', () => {
  const good = { checked: '2026-12-24T12:00:00Z', rubylight: [release('v8.0.3', 'rubylight-setup-8.0.3.exe')], nightjar: [release('7.9.6', 'nightjar.apk')] }
  assert.deepEqual(read(good), good)
  assert.deepEqual(read(JSON.parse(JSON.stringify(releases))), releases)
  const bad: unknown[] = [
    undefined,
    null,
    'no',
    [],
    {},
    { ...good, checked: 5 },
    { ...good, rubylight: [] },
    { ...good, nightjar: undefined },
    { ...good, rubylight: [release('javascript:alert(1)', 'a.exe')] },
    { ...good, rubylight: [release('v8.0.3', '../../evil.exe')] },
    { ...good, rubylight: [release('v8.0.3', '"><b>')] },
    { ...good, rubylight: [{ ...release('v8.0.3', 'a.exe'), date: 'soon' }] },
    { ...good, rubylight: [{ ...release('v8.0.3'), files: [{ name: 'a.exe', size: -1 }] }] },
    { ...good, rubylight: [{ ...release('v8.0.3'), files: [{ name: 'a.exe', size: '12' }] }] },
  ]
  for (const answer of bad) assert.equal(read(answer), undefined, JSON.stringify(answer))
})

test('versions are compared as numbers', () => {
  assert.ok(compare('v8.0.10', 'v8.0.9') > 0)
  assert.ok(compare('7.9.6', 'v8.0.0') < 0)
  assert.equal(compare('v8.0.3', '8.0.3'), 0)
})

test('a page about the newest version hears of the next one, each app for itself', () => {
  const from: Releases = { checked: '2026-12-24T12:00:00Z', rubylight: [release('v8.0.10'), release('v8.0.9')], nightjar: [release('v8.0.9')] }
  assert.equal(newer(from, 'rubylight', '8.0.9')?.tag, 'v8.0.10')
  assert.equal(newer(from, 'nightjar', '8.0.9'), undefined)
  // notes are there before their version is
  assert.equal(newer(from, 'rubylight', '8.1.0'), undefined)
})

test('dates read naturally in both languages', () => {
  assert.equal(day('2026-12-22T10:34:45Z', 'en'), 'December 22, 2026')
  assert.equal(day('2026-12-22T10:34:45Z', 'de'), '22. Dezember 2026')
  // late in the evening in London is already the next day in Berlin, for every reader alike
  assert.equal(day('2026-12-22T23:30:00Z', 'en'), 'December 23, 2026')
})

test('a browser is recognised by what it says about itself', () => {
  const chrome = 'AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36'
  const says: [string, ReturnType<typeof visitor>, { platform?: string; maxTouchPoints?: number }?][] = [
    [`Mozilla/5.0 (Windows NT 10.0; Win64; x64) ${chrome}`, 'windows'],
    [`Mozilla/5.0 (Windows NT 10.0; Win64; x64) ${chrome}`, 'windows', { maxTouchPoints: 10 }],
    ['Mozilla/5.0 (Windows NT 10.0; Win64; x64; Xbox; Xbox Series X) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edge/44.18363.8131', 'unknown'],
    ['Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15', 'mac', { platform: 'MacIntel', maxTouchPoints: 0 }],
    ['Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15', 'ipad', { platform: 'MacIntel', maxTouchPoints: 5 }],
    ['Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1', 'iphone', { maxTouchPoints: 5 }],
    ['Mozilla/5.0 (X11; Linux x86_64; rv:148.0) Gecko/20100101 Firefox/148.0', 'linux'],
    [`Mozilla/5.0 (X11; Linux x86_64) ${chrome}`, 'linux', { platform: 'Linux x86_64', maxTouchPoints: 10 }],
    [`Mozilla/5.0 (X11; Linux x86_64) ${chrome}`, 'android', { platform: 'Linux armv81', maxTouchPoints: 5 }],
    [`Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) ${chrome}`, 'chromebook'],
    ['Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Mobile Safari/537.36', 'android', { maxTouchPoints: 5 }],
    ['Mozilla/5.0 (Android 15; Mobile; rv:148.0) Gecko/148.0 Firefox/148.0', 'android', { maxTouchPoints: 5 }],
    ['Mozilla/5.0 (Linux; Android 9; AFTKA) AppleWebKit/537.36 (KHTML, like Gecko) Silk/130.4.1 like Chrome/130.0.0.0 Safari/537.36', 'firetv'],
    ['Mozilla/5.0 (Linux; Android 12; BRAVIA 4K VH2 Build/STT2.230203.001) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36', 'androidtv'],
    ['Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/108.0.5359.211 Safari/537.36 WebAppManager', 'lgtv'],
    ['Mozilla/5.0 (SMART-TV; LINUX; Tizen 7.0) AppleWebKit/537.36 (KHTML, like Gecko) 94.0.4606.31/7.0 TV Safari/537.36', 'samsungtv'],
    ['curl/8.17.0', 'unknown'],
  ]
  for (const [userAgent, kind, more] of says) assert.equal(visitor({ userAgent, ...more }), kind, userAgent)
})

/** Every text of a page with the place it stands at. */
function* texts(node: unknown, at = ''): Generator<[string, string]> {
  if (typeof node === 'string') yield [at, node]
  else if (node && typeof node === 'object') for (const [key, value] of Object.entries(node)) yield* texts(value, `${at}/${key}`)
}
const pages = { '/pc/': pcText, '/download/': downloadText }

test('both languages say the same things in their own way', () => {
  for (const [page, words] of Object.entries(pages)) {
    const [en, de] = [[...texts(words.en)], [...texts(words.de)]]
    assert.deepEqual(de.map(([at]) => at), en.map(([at]) => at), page)
    for (const [at, text] of [...en, ...de]) assert.ok(text.trim() && text === text.trim() && !text.includes('  '), `${page}${at}: "${text}"`)
  }
})

test('the words keep to the house rules', () => {
  const never = /—|–|\bofficial|offiziell|seamless|nahtlos|revolution|\bfastest|zero.latency|lag.free|experiment|nucleus|untested|ungetestet|\bno account|kein Konto/i
  for (const [page, words] of Object.entries(pages)) for (const lang of ['en', 'de'] as const) for (const [at, text] of texts(words[lang])) {
    const where = `${page} ${lang}${at}: "${text}"`
    assert.doesNotMatch(text, never, where)
    // a release's number comes from the data, never from a text
    assert.doesNotMatch(text, /\b\d+\.\d+\.\d+\b/, where)
    // each language has its own quotation marks, and nobody types straight ones
    assert.doesNotMatch(text.replace(/<[^>]*>/g, ''), lang === 'de' ? /["”]|(?<!„[^“]*)“/ : /["„]|\w'\w/, where)
  }
})

test('a text brings only small tags, and closes them', () => {
  for (const [page, words] of Object.entries(pages)) for (const lang of ['en', 'de'] as const) for (const [at, text] of texts(words[lang])) {
    const open: string[] = []
    for (const [, end, name, more] of text.matchAll(/<(\/?)([a-z]+)([^>]*)>/g)) {
      assert.ok(['b', 'i', 'code'].includes(name ?? '') && ['', ' lang="en"'].includes(more ?? ''), `${page} ${lang}${at}`)
      if (end) assert.equal(open.pop(), name, `${page} ${lang}${at}`)
      else open.push(name ?? '')
    }
    assert.deepEqual(open, [], `${page} ${lang}${at}`)
    assert.equal(text.replace(/<\/?[a-z]+(?: lang="en")?>/g, '').match(/[<>]/), null, `${page} ${lang}${at}`)
  }
})
