/** Everything Rubylight and Nightjar can do: every feature is whole, said in both languages and leads to a guide that has
 *  the chapter. */

import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { test } from 'node:test'
import { reaches, where } from '../src/components/features/text.ts'
import { areas, features, systems } from '../src/data/features.ts'
import { checked } from '../src/data/version.ts'
import { openLibrary } from '../src/docs/library.ts'
import { read } from '../src/docs/markdown.ts'
import { openRepository } from '../src/docs/repository.ts'

const langs = ['en', 'de'] as const

test('an id is a short address of its own', () => {
  // areas and features are both anchors on one page
  const ids = [...areas.map(({ id }) => id as string), ...features.map(({ id }) => id)]
  for (const id of ids) assert.match(id, /^[a-z0-9][a-z0-9-]{2,28}$/)
  assert.equal(new Set(ids).size, ids.length, `twice: ${ids.filter((id, i) => ids.indexOf(id) !== i).join(', ')}`)
})

test('every area has features, and they stand together', () => {
  const order = features.map(({ area }) => area).filter((area, i, all) => area !== all[i - 1])
  assert.deepEqual(order, areas.map(({ id }) => id))
})

test('every feature says everything in both languages', () => {
  for (const { id, name, text } of [...features, ...areas.map(({ id, name, lead }) => ({ id, name: name as { en: string; de: string }, text: lead as { en: string; de: string } }))]) {
    for (const lang of langs) {
      for (const words of [name[lang], text[lang]]) {
        assert.equal(words.trim(), words, id)
        assert.doesNotMatch(words, /[—"]|\s'|'\s|\w'\w|\.\.\.| {2}|!/, `${id}: ${words}`)
        assert.doesNotMatch(words, lang === 'en' ? /[„‚]/ : /[”’]/, `${id}: ${words}`)
      }
      assert.ok(name[lang].length <= 56, `${id} has a long name: ${name[lang]}`)
      assert.doesNotMatch(name[lang], /[.:]$/, id)
      assert.match(text[lang], /[.?]$/, id)
      assert.ok(text[lang].length <= 190, `${id} says a lot: ${text[lang]}`)
    }
  }
  const names = features.flatMap(({ name }) => (name.en === name.de ? [name.en] : [name.en, name.de]))
  assert.equal(new Set(names).size, names.length, names.filter((name, i) => names.indexOf(name) !== i).join(', '))
})

test('where a feature runs reads well for every one', () => {
  for (const { id, on } of features) {
    for (const lang of langs) assert.match(where(on, lang), /^(?:Nightjar|Rubylight|In the browser|Im Browser)/, id)
  }
  assert.equal(where(['android', 'windows', 'mac', 'linux', 'ios'], 'en'), 'Nightjar on Android, iPhone, iPad and computers')
  assert.equal(where(['android', 'windows', 'linux'], 'de'), 'Nightjar auf Android, Windows und Linux')
  // each choice in the filter shows a good part of the list
  for (const place of [...systems, 'moonlight'] as const) assert.ok(features.filter(({ on }) => reaches(on, place)).length > 20, place)
})

test('a mark says what is new in the version the site speaks of', () => {
  for (const { id, since } of features) if (since) assert.match(since, /^\d+\.\d+$/, id)
  assert.ok(features.some(({ since }) => since === checked.version))
})

const version = readFileSync(new URL('../../Cargo.toml', import.meta.url), 'utf8').match(/^version = "(\d+\.\d+)/m)?.[1]
test('every feature leads to a guide that has the chapter', { skip: version === checked.version ? false : `the guides are those of ${version}, the features those of ${checked.version}` }, () => {
  const repository = openRepository()
  const files = new Map([...openLibrary(repository).byFile.values()].map(({ address, file }) => [address, file]))
  for (const { id, guide } of features) {
    const [address = '', anchor] = `/docs/${guide}`.split('#')
    const file = files.get(address)
    assert.ok(file, `${id}: there is no ${address}`)
    if (!anchor) continue
    const text = repository.text(file)
    assert.ok(text.includes(`id="${anchor}"`) || read(text).headings.some((heading) => heading.id === anchor), `${id}: ${file} has no #${anchor}`)
  }
})

test('every little room has a sheet for the night and one for the day', () => {
  const sheets = new Set(readdirSync(new URL('../src/assets/boxes/', import.meta.url)))
  for (const sheet of sheets) {
    const [, name, time] = sheet.match(/^(.+)-(night|day)\.avif$/) ?? []
    assert.ok(name && sheets.has(`${name}-${time === 'night' ? 'day' : 'night'}.avif`), sheet)
  }
})
