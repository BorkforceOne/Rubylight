import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();
const server = await createTestServer();
const { networkLabel, networkLimit, networkRequest, removeNetwork } = await server.ssrLoadModule('/src/components/maintenance/private-networks.ts');
const { dialog } = await server.ssrLoadModule('/src/lib/feedback.svelte.ts');
const { setCsrfToken } = await server.ssrLoadModule('/src/lib/api.ts');

const { render } = await server.ssrLoadModule('svelte/server');
const Panel = (await server.ssrLoadModule('/src/components/maintenance/PrivateNetworks.svelte')).default;
const { awaitingRestart } = await server.ssrLoadModule('/src/components/settings/values.ts');
function panel(overrides = {}, config = { internet_play: true }) {
  const initial = { enabled: true, tailscale: true, zerotier: true, profiles: [], ...overrides };
  const configured = config.internet_play;
  const awaitsRestart = awaitingRestart(config).includes('internet_play');
  return render(Panel, { props: { initial, configured, awaitsRestart, saving: false, onenable() {}, onrestart() {} } }).body;
}

test('standard Tailscale needs no input and keeps custom options in a closed disclosure', () => {
  const html = panel();
  assert.match(html, /<details(?![^>]*open)[^>]*>[\s\S]*Advanced[\s\S]*Coordination server URL[\s\S]*Accept subnet routes[\s\S]*<\/details>/);
  assert.doesNotMatch(html, /autofocus|Network ID/);
  assert.match(html, /<button(?![^>]*disabled)[^>]*>[^<]*Add network/);
  assert.deepEqual(networkRequest('tailscale', '', false), { provider: 'tailscale', network: '', acceptRoutes: false });
  assert.equal(networkRequest('tailscale', ' https://control-server.example ', true).network, 'https://control-server.example');
});

test('ZeroTier labels its own advanced option and accepts one managed ID with pasted separators', () => {
  const html = panel({ tailscale: false });
  assert.match(html, /Network ID \(16 hex digits\)/);
  assert.doesNotMatch(html, /Coordination server URL|maxlength="16"/);
  assert.match(html, /<details(?![^>]*open)[^>]*>[\s\S]*Advanced[\s\S]*Accept subnet routes on this network[\s\S]*<\/details>/);
  assert.match(html, /<button[^>]*disabled[^>]*>[^<]*Add network/);
  for (const id of ['', '012', '12345678901234567', '0123456789abcdeg', '0000000000000000', 'FF123456789abcde']) {
    assert.equal(networkRequest('zerotier', id, true), null);
  }
  assert.deepEqual(networkRequest('zerotier', ' 0123-4567 89aB-cDeF\n', true),
    { provider: 'zerotier', network: '0123456789aBcDeF', acceptRoutes: true });
});

test('a saved ZeroTier profile blocks a duplicate and eight profiles block either provider', () => {
  const zt = { id: 'zero', provider: 'zerotier', network: '0123456789abcdef', state: 'approve', detail: '' };
  const full = [zt, ...Array.from({ length: 7 }, (_, i) => ({ ...zt, id: String(i), provider: 'tailscale' }))];
  assert.equal(networkLimit([zt], 'tailscale'), '');
  assert.equal(networkLimit([zt], 'zerotier', '0123456789ABCDEF'), 'Network already added');
  assert.equal(networkLimit([zt], 'zerotier', '1123456789abcdef'), '');
  assert.equal(networkLimit(full, 'zerotier'), 'Remove a network before adding another');
  const html = panel({ profiles: full });
  assert.match(html, /Remove a network before adding another/);
  assert.match(html, /<button[^>]*disabled[^>]*>[^<]*Add network/);
  assert.match(html, /<button(?![^>]*disabled)[^>]*>[^<]*Remove</);
  assert.match(html, /<select(?![^>]*disabled)/);
  const two = panel({ tailscale: false, profiles: [zt, {...zt, id: 'b', network: '1123456789abcdef', acceptRoutes: true}] });
  assert.equal(two.match(/type="checkbox"/g).length, 3);
  assert.match(two, /checked/);
});

test('save → network poll → restart keeps Add hidden until internet play takes effect', () => {
  const off = panel({ enabled: false }, { internet_play: false });
  assert.match(off, /Turn on Play over the internet/);
  assert.doesNotMatch(off, /Add network/);
  const saved = { internet_play: true, restart_pending: ['internet_play', 'port'] };
  // The next status poll already reports the saved value, even before restart.
  for (const enabled of [false, true]) {
    const waiting = panel({ enabled }, saved);
    assert.match(waiting, /Restart Rubylight/);
    assert.doesNotMatch(waiting, /Add network|Turn on Play over the internet/);
  }
  const restarted = panel({ enabled: true }, { ...saved, restart_pending: [] });
  assert.match(restarted, /Add network/);
  assert.doesNotMatch(restarted, /Restart Rubylight/);
  assert.match(panel({ enabled: true }, { ...saved, restart_pending: ['port'] }), /Add network/);
});

test('enabling internet play saves just that key and uses the existing confirmed restart', () => {
  const page = readFileSync(new URL('./src/pages/Settings.svelte', import.meta.url), 'utf8');
  assert.match(page, /const change = \{ internet_play: true \};\s+await saveChanges\(stored, change, change\);/);
  assert.match(page, /awaitsRestart=\{awaiting\.includes\('internet_play'\)\}/);
  assert.match(page, /await api\.host\.restart\(\);[\s\S]*?await backAfterRestart\([\s\S]*?await load\(\);/);
  assert.match(page, /onenable=\{enableInternetPlay\} onrestart=\{restart\}/);
  assert.match(page, /async function restart\(\) \{\s+if \(!\(await page.confirmRestartHost\(\)\)\) return;/);
});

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

test('a loopback-only host cannot open private networks with a restart', () => {
  const html = panel({ loopbackOnly: true, enabled: true });
  assert.doesNotMatch(html, /Restart Rubylight|Add network/);
  assert.match(html, /Listen address/);
});
