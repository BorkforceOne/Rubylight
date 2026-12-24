import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

const server = await createTestServer({ configFile: false });
const { hasPairingAddress, pairLinkTarget } = await server.ssrLoadModule('/src/components/devices/pairLink.ts');

test('a pairing QR needs a LAN address, not the fallback PC name or a VPN-only list', () => {
  assert.equal(hasPairingAddress(null), false);
  assert.ok(hasPairingAddress({ pc_addresses: ['192.0.2.1'] }));
  assert.equal(hasPairingAddress({ pc_address: 'game-pc:48589', pc_addresses: ['100.64.0.5:48589'] }), false);
  for (const pc_address of ['127.0.0.1:48589', '::1', '[::1]:48589']) assert.equal(hasPairingAddress({ pc_address }), false);
  for (const pc_address of ['192.0.2.1:48589', '2001:db8::1', '[2001:db8::1]:48589']) assert.ok(hasPairingAddress({ pc_address }));
});

test('PIN and QR links reach either the requested method or its prerequisite', () => {
  assert.equal(pairLinkTarget('pin', 0, true), 'waiting');
  assert.equal(pairLinkTarget('pin', 0, false), 'waiting');
  assert.equal(pairLinkTarget('pin', 1, true, true), 'allow');
  assert.equal(pairLinkTarget('pin', 1, false), 'pin');
  assert.equal(pairLinkTarget('qr', 0, false), 'allow');
  assert.equal(pairLinkTarget('qr', 1, true, true), 'allow');
  assert.equal(pairLinkTarget('qr', 0, true), 'qr');
});

test('any other page address leads nowhere', () => {
  for (const want of [null, '', 'other', 'PIN']) assert.equal(pairLinkTarget(want, 1, true), null);
});
