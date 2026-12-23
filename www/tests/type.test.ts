import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, together } from '../src/lib/type.ts'

const seen = (text: string) => together(text).replaceAll('\u00a0', '_')

test('a number keeps its unit, a month its day and a version its number', () => {
  assert.equal(seen('6.9 ms at 60 FPS and 40 Mbit/s'), '6.9_ms at 60_FPS and 40_Mbit/s')
  assert.equal(seen('1 % und 3,59 €'), '1_% und 3,59_€')
  assert.equal(seen('am 23. Oktober 2026, on 3 May, on October 23'), 'am 23._Oktober 2026, on 3_May, on October_23')
  assert.equal(seen('Windows 10 or 11 23H2 on a Retroid Pocket 6'), 'Windows_10 or 11 23H2 on a Retroid Pocket_6')
  assert.equal(seen('60 Mal pro Sekunde'), '60_Mal pro Sekunde')
})

test('other words stay as they are', () => {
  for (const text of ['4 messages', 'in 3 Malbüchern', 'It may 5', 'some 2 percents']) assert.equal(together(text), text)
})

test('only what one reads is changed', () => {
  const html = '<!-- 5 ms --><p title="5 ms">5 ms <code>5 ms</code></p><script>5 ms</script><style>a{b:5 ms}</style><pre>5 ms</pre>'
  assert.equal(page(html), html.replace('>5 ms <code>', '>5\u00a0ms <code>'))
})
