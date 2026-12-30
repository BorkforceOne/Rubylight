import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

const source = (path) => readFileSync(new URL(`./src/${path}`, import.meta.url), 'utf8').replace(/\s+/g, ' ');

test('Open in Nightjar is the same link as Copy pairing link, beside it', () => {
  const qr = source('components/devices/QrPairing.svelte');
  assert.match(qr, /<CopyButton value=\{code\.uri\} label="Copy pairing link" what="the pairing link" showLabel \/> <Button size="sm" href=\{code\.uri\}>Open in Nightjar<\/Button>/);
});

test('the console router leaves a link to another origin to the browser', () => {
  // A rubylight: URL has the origin "null", so the click reaches the system's handler.
  assert.equal(new URL('rubylight://pair?v=1&host=pc').origin, 'null');
  assert.match(source('lib/router.svelte.ts'), /if \(url\.origin !== location\.origin \|\|/);
});

test('the QR way is named in words and the expiry line stays out of the quiet zone', () => {
  const panel = source('components/devices/PairPanel.svelte');
  assert.match(panel, /selected === 'qr' \? 'Use PIN' : 'Scan QR code'/);
  assert.match(panel, /!hasAddress \|\| asking \? 'pin'/);
  assert.match(panel, /\{#if selected === 'pin'\}\{@render pinWay\(\)\}/);
  assert.match(panel, /!pairingOff && selected === 'qr'\} <section/);
  assert.match(panel, /<h3 id="pair-qr"[^>]*>Scan with Nightjar<\/h3>/);
  assert.doesNotMatch(panel, /<Icon name="image"/);

  const qr = source('components/devices/QrPairing.svelte');
  const frameStart = qr.indexOf('<div class="frame"');
  const detailsStart = qr.indexOf('<div class="details"', frameStart);
  assert.ok(frameStart >= 0 && detailsStart > frameStart);
  const frame = qr.slice(frameStart, detailsStart);
  assert.doesNotMatch(frame, /class="time"/);
  assert.match(frame, /<img src=\{image\} alt="Pairing QR code for \{code\.address\}" width="240" height="240" \/>/);
  const afterFrame = qr.slice(detailsStart, qr.indexOf('<style>'));
  assert.match(afterFrame, /<div class="expiry"> <p class="muted" aria-live="off">Works once, for <span class="num">\{countdown\}<\/span>\.<\/p> <span class="time" aria-hidden="true"><span style:inline-size="\{Math\.min\(100, \(left \/ LIFETIME\) \* 100\)\}%"><\/span><\/span> <\/div>/);
  assert.match(qr, /\.frame \{[^}]*width: 280px;[^}]*height: 280px;[^}]*padding: calc\(var\(--space-4\) \+ var\(--space-1\)\);[^}]*background: var\(--qr-paper\);/);
  assert.doesNotMatch(qr, /\.time \{[^}]*position: absolute;/);
  assert.match(qr, /@media \(prefers-reduced-motion: reduce\) \{ \.frame:not\(\.expired\) img \{ animation: none; \} \.time span \{ transition: none; \} \}/);
});

const server = await createTestServer();
const { QrRequest } = await server.ssrLoadModule('/src/components/devices/qr-request.svelte.ts');
const { api } = await server.ssrLoadModule('/src/lib/api.ts');

function pairing(t) {
  const calls = [];
  t.mock.method(api.clients, 'pairingQr', (address, access) => {
    const reply = Promise.withResolvers();
    calls.push({ address, access, ...reply });
    return reply.promise;
  });
  return { calls, request: new QrRequest() };
}

function result(id) {
  return { expires_in_seconds: 180, codes: ['primary', 'other'].map(address => ({
    address, svg: '<svg>' + id + '</svg>', uri: 'rubylight://pair?' + id + '-' + address,
  })) };
}

test('rapid access changes publish only the final choice and preserve the selected address', async t => {
  const { calls, request } = pairing(t);
  let access = 'play';
  const create = () => request.create(access);
  const initial = create();
  calls[0].resolve(result('initial'));
  await initial;
  request.chosen = 'other';
  access = 'view';
  const replacing = create();
  assert.equal(request.code, undefined);
  access = 'play';
  await create();
  access = 'all';
  await create();
  assert.equal(calls.length, 2);
  calls[1].resolve(result('obsolete'));
  await Promise.resolve();
  assert.equal(request.code, undefined);
  assert.equal(request.busy, true);
  assert.deepEqual(calls.map(c => c.access), ['play', 'view', 'all']);
  calls[2].resolve(result('latest'));
  await replacing;
  assert.equal(request.code.uri, 'rubylight://pair?latest-other');
});

test('a late reply after closing pairing cannot publish over a reopened panel', async t => {
  const { calls, request } = pairing(t);
  const first = request.create('play');
  request.dispose();
  const next = new QrRequest();
  const second = next.create('view');
  calls[1].resolve(result('current'));
  await second;
  calls[0].resolve(result('old'));
  await first;
  assert.equal(request.code, undefined);
  assert.equal(next.code.uri, 'rubylight://pair?current-primary');
});

test('failed replacement leaves no QR image or link data and retry keeps the selected address', async t => {
  const { calls, request } = pairing(t);
  const initial = request.create('play');
  calls[0].resolve(result('initial'));
  await initial;
  request.chosen = 'other';
  const replacement = request.create('view');
  calls[1].reject(new Error('offline'));
  await replacement;
  assert.equal(request.error, 'offline');
  assert.equal(request.busy, false);
  assert.equal(request.code, undefined);
  assert.deepEqual(request.codes, []);
  const retry = request.create('view');
  assert.equal(request.error, '');
  calls[2].resolve(result('retry'));
  await retry;
  assert.equal(request.code.uri, 'rubylight://pair?retry-other');
});

test('a new code follows a PC whose address changed while the page was open', async t => {
  // clients.rs `pairing_qr`: an address the PC no longer has is refused, and every code of the PC comes back.
  let addresses = ['10.0.0.2', '100.64.0.7'];
  t.mock.method(api.clients, 'pairingQr', async (address = '') => {
    if (address && !addresses.includes(address)) throw new Error(address + ' is not an address of this PC');
    return { expires_in_seconds: 180, codes: addresses.map(address => ({ address, svg: '<svg/>', uri: 'rubylight://pair?' + address })) };
  });
  const request = new QrRequest();
  await request.create('play');
  assert.equal(request.code.address, '10.0.0.2');
  addresses = ['192.168.1.9', '100.64.0.7'];
  await request.create('play');
  assert.equal(request.error, '');
  assert.equal(request.code.address, '192.168.1.9');
  assert.equal(request.chosen, '192.168.1.9');
  // A choice that is still there stays.
  request.chosen = '100.64.0.7';
  await request.create('view');
  assert.equal(request.code.address, '100.64.0.7');
});

test('expiry waits for manual renewal and starts a full new lifetime', async t => {
  const { calls, request } = pairing(t);
  let now = 1000;
  t.mock.method(Date, 'now', () => now);
  const initial = request.create('play');
  calls[0].resolve(result('initial'));
  await initial;
  assert.equal(request.expired(now + 179999), false);
  now += 180000;
  assert.equal(request.expired(now), true);
  assert.equal(calls.length, 1);
  const renew = request.create('play');
  assert.equal(request.code, undefined);
  calls[1].resolve(result('renewed'));
  await renew;
  assert.equal(request.expired(now), false);
  assert.equal(request.expires, now + 180000);
  assert.equal(request.code.uri, 'rubylight://pair?renewed-primary');
});

test('a superseded failure stays hidden while the final access choice loads', async t => {
  const { calls, request } = pairing(t);
  const pending = request.create('all');
  await request.create('view');
  calls[0].reject(new Error('obsolete failure'));
  await Promise.resolve();
  assert.equal(request.error, '');
  assert.equal(request.busy, true);
  assert.equal(calls[1].access, 'view');
  calls[1].resolve(result('current'));
  await pending;
  assert.equal(request.code.uri, 'rubylight://pair?current-primary');
});
