/** An iPhone that ends at iOS 16 knows no popovers. There src/lib/panel.ts opens them, and nobody who has a newer one would
 *  notice when that stops working. */
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { test } from 'node:test'

const src = new URL('../src/', import.meta.url)
const files = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((file) => /\.(astro|css|ts)$/.test(file) && !/\bpanel\.ts$/.test(file))

test('every panel also opens in a browser without popovers', () => {
  const wrong = files.flatMap((file) => {
    const text = readFileSync(new URL(file, src), 'utf8')
    // An unknown name costs such a browser the whole rule, unless it stands in :is().
    const bare = text.replaceAll(':is(.open, :popover-open)', '').replaceAll('@supports not selector(:popover-open)', '')
    return [
      ...(bare.includes(':popover-open') ? [`${file}: write :is(.open, :popover-open)`] : []),
      ...(/\b(show|hide|toggle)Popover\b/.test(text) ? [`${file}: leave opening and closing to src/lib/panel.ts`] : []),
    ]
  })
  assert.deepEqual(wrong, [])
})
