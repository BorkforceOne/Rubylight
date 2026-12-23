/** The check that keeps data from somebody's home off the site. Every address in here is made up. */

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { describe, findPrivate } from '../src/docs/private.ts'

const values = (text: string) => findPrivate(text).map(({ value }) => value)

test('addresses of private networks are found', () => {
  for (const address of ['10.11.12.13', '172.20.30.40', '192.168.123.45', '169.254.10.20', '100.99.88.77']) {
    assert.deepEqual(values(`The PC at ${address}.`), [address])
    assert.deepEqual(values(`<code>https://${address}:47990/</code>`), [address])
  }
})

test('samples, loopback, public addresses and version numbers are fine', () => {
  for (const text of ['127.0.0.1:47990', '0.0.0.0', '192.168.1.20', '10.0.0.0/8', '100.64.0.0/10', '8.8.8.8', '172.32.0.1', '100.128.0.1', '224.0.0.251', 'driver 10.0.19041.1', '32.0.10.11.12', 'v10.11.12.130.4', '999.168.123.45', 'the emulator’s 10.0.2.2', 'aa:bb:cc:dd:ee:ff', '00:00:5E:00:53:01', '00-00-5e-00-53-af', '#10.11']) {
    assert.deepEqual(values(text), [], text)
  }
})

test('hardware addresses, device serials and mail addresses are found', () => {
  assert.deepEqual(values('MAC 12:34:56:78:9a:bc and 12-34-56-78-9A-BC'), ['12:34:56:78:9a:bc', '12-34-56-78-9A-BC'])
  assert.deepEqual(values('MAC 00:00:5e:00:54:01'), ['00:00:5e:00:54:01'], 'beside the range for documents')
  assert.deepEqual(values('adb -s ABC123DEF456 shell'), ['ABC123DEF456'])
  assert.deepEqual(values('write to somebody@somewhere.net'), ['somebody@somewhere.net'])
  assert.deepEqual(values('adb shell getprop, git@github.com:a/b.git, somebody@example.com, sha 12:34:56:78:9a:bc:de'), [])
})

test('a finding names the line, hides the value and says what to do', () => {
  const [finding] = findPrivate('one\ntwo\nat 10.11.12.13')
  assert.ok(finding)
  assert.equal(describe(finding), 'line 3 shows somebody’s network address (10…). Write 192.168.1.20 for the PC or 192.168.1.21 for a device in its place, or name it as an exception in src/docs/private.ts.')
})
