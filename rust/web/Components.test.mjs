import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();
const server = await createTestServer();
const load = async (path) => (await server.ssrLoadModule(path)).default;
const { render } = await server.ssrLoadModule('svelte/server');
const { createRawSnippet } = await server.ssrLoadModule('svelte');
const { returnFocus } = await server.ssrLoadModule('/src/lib/design/focus.ts');
const html = (text) => createRawSnippet(() => ({ render: () => `<span>${text}</span>` }));
const body = async (name, props) => render(await load(`/src/components/${name}.svelte`), { props }).body;

test('a status is always spelled out, never colour alone', async () => {
  assert.match(await body('StatusPill', { status: 'streaming' }), /Streaming/);
  assert.match(await body('StatusPill', { status: 'error', label: 'Encoder failed' }), /Encoder failed/);
});

test('banners announce themselves only when asked, and a failure as an alert', async () => {
  assert.doesNotMatch(await body('Banner', { title: 'Pairing is on' }), /role=/);
  assert.match(await body('Banner', { tone: 'danger', live: true, title: 'Capture failed' }), /role="alert"/);
  assert.match(await body('Banner', { tone: 'warn', live: true, title: 'No audio' }), /role="status"/);
  assert.match(await body('Banner', { title: 'x', ondismiss: () => {} }), /aria-label="Dismiss"/);
});

test('a dialog is named by its title and described by its description', async () => {
  const out = await body('Dialog', { open: true, title: 'Unpair Pixel 9?', description: 'It needs a new PIN.' });
  const label = out.match(/aria-labelledby="([^"]+)"/)[1];
  const description = out.match(/aria-describedby="([^"]+)"/)[1];
  assert.match(out, new RegExp(`id="${label}"[^>]*>Unpair Pixel 9\\?`));
  assert.match(out, new RegExp(`id="${description}"[^>]*>It needs a new PIN.`));
});

test('a wide table scrolls in a named region that the keyboard can reach', async () => {
  const out = await body('Table', { caption: 'Connected devices', children: html('rows') });
  assert.match(out, /role="region" aria-label="Connected devices" tabindex="0"/);
  assert.match(out, /<caption class="[^"]*visually-hidden[^"]*">Connected devices<\/caption>/);
});

test('one skeleton per region speaks, the rest are hidden', async () => {
  assert.match(await body('Skeleton', { label: 'Loading devices' }), /role="status"[\s\S]*Loading devices/);
  assert.match(await body('Skeleton', { lines: 3 }), /aria-hidden="true"/);
});

test('inputs and selects report an invalid value to assistive tech', async () => {
  assert.match(await body('Input', { id: 'port', invalid: true, describedby: 'port-error' }),
    /aria-invalid="true"[^>]*aria-describedby="port-error"|aria-describedby="port-error"[^>]*aria-invalid="true"/);
  const select = await body('Select', { value: 'b', options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] });
  assert.match(select, /<option value="b"[^>]*selected/);
  assert.doesNotMatch(select, /aria-invalid/);
});

test('a pairing request shows its address first and apart from the name it chose', async () => {
  const request = { uniqueid: 'a', name: 'Living room TV (from 192.168.4.20)', address: '127.0.0.1', age_seconds: 3, webrtc: true };
  for (const out of [await body('PairingBanner', { requests: [request] }), await body('devices/PendingRequest', { request })]) {
    const from = out.indexOf('Pairing request from this PC (a tunnel or proxy)');
    assert.ok(from >= 0, out);
    assert.ok(from < out.indexOf('Living room TV'), out);
    assert.match(out, /<span class="from[^"]*">Pairing request from this PC/);
    assert.doesNotMatch(out, /127\.0\.0\.1/);
  }
  const banner = await body('PairingBanner', { requests: [{ ...request, address: '192.168.4.30' }] });
  assert.match(banner, /<span class="from[^"]*">Pairing request from 192\.168\.4\.30<\/span>/);
  assert.match(banner, /<strong class="name[^"]*">Living room TV \(from 192\.168\.4\.20\) wants to pair\.<\/strong>/);
  assert.ok(banner.indexOf('Pairing request from') < banner.indexOf('Living room TV'), banner);
});

test('a pairing request from the internet asks the owner to expect it', async () => {
  const request = { uniqueid: 'a', name: 'Phone', address: '203.0.113.7', internet: true, age_seconds: 3 };
  const banner = await body('PairingBanner', { requests: [request] });
  assert.match(banner, /Phone wants to pair from the internet\./);
  assert.match(banner, /only if you expect this device/);
  assert.match(await body('devices/PendingRequest', { request }), /From the internet: enter its PIN only if you expect this device\./);
  const tunnelled = await body('devices/PendingRequest', { request: { ...request, address: '127.77.3.4' } });
  assert.match(tunnelled, /Pairing request from a device over the internet/);
  const local = await body('PairingBanner', { requests: [{ ...request, address: '192.168.4.30', internet: false }] });
  assert.doesNotMatch(local, /internet|expect/);
});

test('only a distinct PIN wait offers Decline, on both pairing surfaces', async () => {
  const plain = { uniqueid: 'tv', name: 'Den TV', age_seconds: 2, webrtc: true };
  const request = { ...plain, request_id: '4ccb916c-6ae5-4d86-b59c-d2b286a6305a' };
  for (const show of [item => body('PairingBanner', { requests: [item] }), item => body('devices/PendingRequest', { request: item })]) {
    assert.doesNotMatch(await show(plain), /Decline/);
    assert.doesNotMatch(await show({ ...plain, request_id: '' }), /Decline/);
    const form = (await show(request)).replaceAll(/<!--.*?-->/g, '');
    assert.match(form, /<button [^>]*type="button"[^>]*>\s*Decline</);
    assert.match(form, /Paired devices keep their access/);
    assert.doesNotMatch(form, new RegExp(request.request_id));
  }
});

test('a button removed under the focus hands it on, and one the focus has left does not', () => {
  const saved = [globalThis.document, globalThis.requestAnimationFrame];
  const body = {};
  const run = (moves) => {
    const on = {};
    const node = { closest: () => null, parentElement: null, contains: () => false,
      addEventListener: (type, handler) => (on[type] = handler), removeEventListener() {} };
    let focused = 0;
    const action = returnFocus(node, () => ({ focus: () => focused++ }));
    for (const [type, event] of moves) on[type](event);
    action.destroy();
    return focused;
  };
  try {
    globalThis.document = { body, activeElement: body };
    globalThis.requestAnimationFrame = (step) => step();
    // Chromium reports the focus leaving, to nowhere, while it removes or disables the button.
    assert.equal(run([['focusin', {}], ['focusout', { relatedTarget: null }]]), 1);
    assert.equal(run([['focusin', {}], ['focusout', { relatedTarget: {} }]]), 0);
    assert.equal(run([]), 0);
    // Another control took the focus meanwhile and keeps it.
    globalThis.document.activeElement = {};
    assert.equal(run([['focusin', {}], ['focusout', { relatedTarget: null }]]), 0);
  } finally {
    [globalThis.document, globalThis.requestAnimationFrame] = saved;
  }
});

test('a background switch says what it stops while no mode can run games, and only then', async () => {
  const hint = (host, on) => body('BackgroundGameHint', { host, on, blocks: 'Nothing starts on this device while this is on' });
  const blocked = await hint({ background_mode: 'workstation' }, true);
  assert.match(blocked, /role="status"[\s\S]*Nothing starts on this device while this is on/);
  assert.match(blocked, /<a href="\/settings\/games\?setting=background_mode"[^>]*>Background game mode<\/a>[\s\S]*turn this off to\s+stream as usual/);
  // The default is Workstation, also where the setting was never saved.
  assert.match(await hint({}, true), /Nothing starts on this device/);
  // Off, or before the host answered, it only explains.
  for (const quiet of [await hint({}, false), await hint(null, true)]) {
    assert.doesNotMatch(quiet, /Nothing starts/);
    assert.match(quiet, /With Workstation, the game stays closed/);
  }
  const helper = await hint({ background_mode: 'coop_helper' }, true);
  assert.match(helper, /The co-op helper runs these games/);
  assert.doesNotMatch(helper, /Nothing starts|choose Co-op helper/);
});

test('a game that needs a real HDR display says what to do on this PC, one click away', async () => {
  const card = (view, edited = false) => body('library/HdrDisplayCard', {
    app: { name: 'Atomfall', uuid: 'a', ...(view ? { 'hdr-display': view } : {}) }, edited, onchanged: async () => {},
  });
  assert.doesNotMatch(await card(null), /HDR|<button/);
  const play = await card({ state: 'play', display: 'Living room TV' });
  assert.match(play, /only offers HDR on a real HDR display/);
  assert.match(play, /<button[\s\S]*Play it on Living room TV/);
  assert.match(await card({ state: 'play', display: 'Living room TV' }, true), /<button[^>]*disabled/);
  const ready = await card({ state: 'ready', display: 'Living room TV', hdr10: false, undo: true });
  assert.match(ready, /Plays on Living room TV[\s\S]*turn HDR on[\s\S]*<button[\s\S]*Read as HDR10[\s\S]*Undo/);
  const read = await card({ state: 'ready', display: 'Living room TV', hdr10: true, undo: false });
  assert.match(read, /Keep HDR on in the game[\s\S]*Read as Windows reports it/);
  // Set up by hand: there is no click to undo.
  assert.doesNotMatch(read, /Undo/);
  const connect = await card({ state: 'connect' });
  assert.match(connect, /dummy plug that reports HDR/);
  assert.doesNotMatch(connect, /<button/);
});

test('a background switch can’t be turned on while no mode runs games, and can always be turned off', async () => {
  const { backgroundSwitchLocked: locked } = await server.ssrLoadModule('/src/components/BackgroundGameHint.svelte');
  for (const host of [{ background_mode: 'workstation' }, {}]) {
    assert.equal(locked(host, false, false), true);
    assert.equal(locked(host, true, true), false);
    // Turned off but not saved yet: turning it back on only undoes the edit.
    assert.equal(locked(host, true, false), false);
    // On in the draft before the host's mode was read: it has to come off.
    assert.equal(locked(host, false, true), false);
  }
  assert.equal(locked({ background_mode: 'coop_helper' }, false, false), false);
  // Settings that were not read must not lock a switch.
  assert.equal(locked(null, false, false), false);
  for (const editor of ['devices/DeviceEditor', 'library/AppEditor']) {
    const source = await readFile(new URL(`./src/components/${editor}.svelte`, import.meta.url), 'utf8');
    assert.match(source, /backgroundSwitchLocked\((?:hostConfig, saved\.|host, draft\.savedFlag\()/, editor);
  }
});
