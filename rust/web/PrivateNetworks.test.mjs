import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();
const server = await createTestServer();
const { networkLabel, removeNetwork } = await server.ssrLoadModule('/src/components/maintenance/private-networks.ts');
const { dialog } = await server.ssrLoadModule('/src/lib/feedback.svelte.ts');
const { setCsrfToken } = await server.ssrLoadModule('/src/lib/api.ts');

test('networkLabel names the provider and optional network identifier', () => {
  assert.equal(networkLabel({ provider: 'tailscale', network: 'example.ts.net' }), 'Tailscale example.ts.net');
  assert.equal(networkLabel({ provider: 'tailscale', network: '  ' }), 'Tailscale');
  assert.equal(networkLabel({ provider: 'zerotier', network: '8056c2e21c000001' }), 'ZeroTier 8056c2e21c000001');
});

test('removing a private network cancels without calling the API and posts only after confirmation', async () => {
  const posted = [];
  const ran = [];
  setCsrfToken('csrf-test');
  globalThis.fetch = async (path, init) => {
    posted.push({
      path,
      method: init.method ?? 'GET',
      body: JSON.parse(init.body),
      csrf: init.headers?.['X-CSRF-Token'],
    });
    return new Response(
      JSON.stringify({ enabled: true, tailscale: true, zerotier: true, profiles: [] }),
      { status: 200, headers: { 'content-type': 'application/json' } },
    );
  };
  const run = async (task) => {
    ran.push('run');
    await task();
  };
  const answer = async (pending, yes) => {
    const before = posted.length;
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.ok(dialog.current, 'confirmation dialog opens before removing');
    assert.equal(dialog.current.confirm, 'Remove');
    assert.equal(dialog.current.danger, true);
    assert.equal(posted.length, before, 'no API request is sent before the user confirms');
    const seen = { title: dialog.current.title, message: dialog.current.message };
    dialog.current.resolve(yes);
    const result = await pending;
    return { result, seen };
  };
  const profile = { id: 'ts-1', provider: 'tailscale', network: 'example.ts.net' };
  try {
    const cancelled = await answer(removeNetwork(profile, run), false);
    assert.equal(cancelled.result, false);
    assert.equal(cancelled.seen.title, 'Remove Tailscale example.ts.net?');
    assert.match(cancelled.seen.message, /disconnects its streams and deletes this app’s local network identity/);
    assert.deepEqual(ran, []);
    assert.deepEqual(posted, []);
    assert.equal(dialog.current, null);

    const confirmed = await answer(removeNetwork(profile, run), true);
    assert.equal(confirmed.result, true);
    assert.deepEqual(ran, ['run']);
    assert.deepEqual(posted, [
      { path: '/api/private-networks', method: 'POST', body: { remove: 'ts-1' }, csrf: 'csrf-test' },
    ]);
    assert.equal(dialog.current, null);
  } finally {
    delete globalThis.fetch;
  }
});

test('PrivateNetworks.svelte guards the Remove button behind removeNetwork confirmation', () => {
  const source = readFileSync(new URL('./src/components/maintenance/PrivateNetworks.svelte', import.meta.url), 'utf8');
  assert.match(source, /import \{ removeNetwork/);
  assert.match(source, /onclick=\{\(\) => remove\(profile\)\}>Remove<\/button>/);
  assert.match(source, /await removeNetwork\(profile,/);
  assert.match(source, /Manage private networks in the console opened on the PC itself\./);
});
