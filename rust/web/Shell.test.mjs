import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

// The shell: the rail with Search and this PC, the live badge, and the phone's bars.
globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();
const server = await createTestServer();
const { liveBadge } = await server.ssrLoadModule('/src/lib/shell.ts');
const sessionMod = await server.ssrLoadModule('/src/lib/session.svelte.ts');

const source = name => readFileSync(new URL(`./src/${name}`, import.meta.url), 'utf8');

test('the live badge says what plays now, and nothing while the PC idles', () => {
  assert.equal(liveBadge(null), null, 'the host has not said yet');
  assert.equal(liveBadge({ streams: 0, app: '' }), null);
  // A game that runs with no device watching is not live.
  const running = liveBadge({ streams: 0, app: 'Portal 2' });
  assert.deepEqual([running.label, running.streaming], ['Portal 2 is running', false]);
  const live = liveBadge({ streams: 1, app: 'Portal 2' });
  assert.deepEqual([live.label, live.streaming], ['Live · Portal 2', true]);
  assert.match(live.title, /^One device is streaming\./);
  // Streams without a named app (the desktop) count the streams instead.
  assert.equal(liveBadge({ streams: 1, app: '' }).label, 'Live · 1 stream');
  const two = liveBadge({ streams: 2, app: '' });
  assert.equal(two.label, 'Live · 2 streams');
  assert.match(two.title, /^2 streams are running\./);
});

test('Search, the live badge and this PC sit in the rail, and a phone gets a top bar, tabs and a menu', () => {
  const app = source('App.svelte');
  assert.match(app, /matchMedia\('\(max-width: 860px\)'\)/);
  assert.match(app, /<div class="shell" class:compact /, 'the stylesheet follows the same switch');
  // One Search at a time, and one place each for the theme and Sign out: no hidden duplicate for
  // a screen reader or a test to find.
  assert.equal((app.match(/\{@render search\(\)\}/g) ?? []).length, 2);
  assert.match(app, /\{#if compact\}\s*<header class="topbar">\s*\{@render brand\(\)\}\s*\{#if !pageSearch\}\{@render search\(\)\}\{\/if\}/);
  assert.match(app, /\{#if !compact\}\s*<div class="brand-row">\{@render brand\(\)\}<\/div>\s*\{#if !pageSearch\}\{@render search\(\)\}\{\/if\}/);
  assert.equal((app.match(/<ThemeSwitch /g) ?? []).length, 1);
  assert.match(app, /\{#if compact\}\s*<div class="pc-sheet">[^]*?\{@render pcActions\(\)\}[^]*?\{:else\}[^]*?\{#if pcOpen\}<div class="pc-menu" id="pc-menu">\{@render pcActions\(\)\}/);
  // Home shows the stream itself, so the badge is for every other page.
  assert.match(app, /\{#if badge && !compact && route\.path !== '\/'\}<LiveBadge \{badge\} \/>\{\/if\}/);
  assert.match(app, /<nav class="dock" aria-label="Tabs">/);
  const theme = source('components/shell/ThemeSwitch.svelte');
  assert.match(theme, /role="group" aria-label="Theme"/);
  assert.match(theme, /aria-pressed=\{theme === option\.value\}/);
});

test('a late poll cannot replace the next sign-in’s pairing banner or live status', async t => {
  const { api, setCsrfToken } = await server.ssrLoadModule('/src/lib/api.ts');
  const { session, refreshPending, refreshLive } = sessionMod;
  const original = globalThis.fetch;
  const before = { state: session.state, pending: session.pending, live: session.live };
  t.after(() => {
    globalThis.fetch = original;
    Object.assign(session, before);
    setCsrfToken('');
  });
  let release;
  const late = new Promise(resolve => { release = resolve; });
  const calls = [];
  globalThis.fetch = async path => {
    calls.push(path);
    if (path === '/api/auth/logout') return Response.json({ status: true });
    if (path === '/api/csrf-token') return Response.json({ csrf_token: 'anonymous' });
    if (path === '/api/auth/login') return Response.json({ csrf_token: 'second' });
    if (path === '/api/clients/pending') {
      await late;
      return Response.json({ requests: [{ name: 'Previous client' }] });
    }
    if (path === '/api/session/status') {
      await late;
      throw new TypeError('Old connection closed');
    }
    throw new Error('Unexpected request');
  };
  setCsrfToken('first');
  session.state = 'signed-in';
  const previous = Promise.all([refreshPending(), refreshLive(true)]);
  await api.auth.logout();
  await api.auth.login('user', 'fixture', false);
  session.pending = [{ name: 'Current client' }];
  session.live = { streams: 1, app: 'Current' };
  release();
  await previous;
  assert.deepEqual(calls, ['/api/clients/pending', '/api/session/status', '/api/auth/logout', '/api/csrf-token', '/api/auth/login']);
  assert.deepEqual(session.pending, [{ name: 'Current client' }]);
  assert.deepEqual(session.live, { streams: 1, app: 'Current' });
});

test('a late poll cannot bring back a declined PIN wait or displace the active banner', async t => {
  const { api } = await server.ssrLoadModule('/src/lib/api.ts');
  const { session, refreshPending, finishPending } = sessionMod;
  const original = api.clients.pending;
  const before = { state: session.state, pending: session.pending };
  t.after(() => {
    api.clients.pending = original;
    Object.assign(session, before);
  });
  const first = { uniqueid: 'device', name: 'Phone', request_id: 'bbc85060-79f3-466c-8e3b-6292e9248fde' };
  const other = { uniqueid: 'tv', name: 'Console', request_id: '358653c2-d8af-4981-933a-235ba92be02f' };
  const retry = { ...first, request_id: '86376b17-2115-4ebe-926e-f9ccb5f6b8eb' };
  session.state = 'signed-in';
  session.pending = [first, other];
  api.clients.pending = async () => ({ requests: [other, { ...first, age_seconds: 8 }] });
  await refreshPending();
  assert.deepEqual(session.pending, [{ ...first, age_seconds: 8 }, other]);
  const stale = refreshPending();
  finishPending(first);
  await stale;
  assert.deepEqual(session.pending, [other]);
  const previous = refreshPending();
  api.clients.pending = async () => ({ requests: [retry, other] });
  await Promise.all([previous, refreshPending()]);
  finishPending(first);
  assert.deepEqual(session.pending, [other, retry]);
});

test('Overview, Sessions, Library and the shell heartbeat share one /api/session/status poll', async () => {
  for (const page of ['pages/Overview.svelte', 'pages/Sessions.svelte', 'pages/Library.svelte']) {
    const text = source(page);
    assert.match(text, /fetchSessionStatus\(\)/, page);
    assert.doesNotMatch(text, /api\.sessions\.status\(\)/, page);
  }
  const mod = sessionMod;
  const { route } = await server.ssrLoadModule('/src/lib/router.svelte.ts');
  const realFetch = globalThis.fetch;
  const previousPath = route.path;
  let statusCalls = 0;
  let guestCalls = 0;
  let guestPollHeader = null;
  let metadataCalls = 0;
  globalThis.fetch = async (url, init) => {
    const path = String(url);
    if (path.endsWith('/api/session/status')) {
      statusCalls++;
      return new Response(
        JSON.stringify({ status: true, activeSessions: 1, appRunning: true, appName: 'Portal 2', appId: 1 }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (path.endsWith('/api/session-guests')) {
      guestCalls++;
      guestPollHeader = init?.headers?.['X-Rubylight-Poll'] ?? null;
      return new Response(
        JSON.stringify({ status: true, guests: [], waiting: [] }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    if (path.endsWith('/api/metadata')) {
      metadataCalls++;
      return new Response(
        JSON.stringify({ status: true, encoder_status: { state: 'ready', h264: true } }),
        { status: 200, headers: { 'Content-Type': 'application/json' } },
      );
    }
    return new Response(JSON.stringify({ status: true, requests: [] }), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    });
  };
  try {
    mod.session.state = 'signed-in';
    route.path = '/';
    const [a, b] = await Promise.all([mod.fetchSessionStatus(), mod.fetchSessionStatus()]);
    assert.equal(a.appName, 'Portal 2');
    assert.equal(b.appName, 'Portal 2');
    assert.equal(statusCalls, 1, 'concurrent callers coalesce onto one request');
    // Immediately afterwards on Home, heartbeat skips both duplicate /api/session/status and /api/session-guests.
    await mod.heartbeat();
    assert.equal(statusCalls, 1, 'heartbeat reuses fresh status');
    assert.equal(guestCalls, 0, 'heartbeat suppresses /api/session-guests on Home');
    assert.deepEqual(mod.session.live, { streams: 1, app: 'Portal 2' });
    // Outside Home, heartbeat polls /api/session-guests marked as a background poll.
    route.path = '/library';
    await mod.heartbeat();
    assert.equal(guestCalls, 1, 'heartbeat polls /api/session-guests outside Home');
    assert.equal(guestPollHeader, '1');
    // Concurrent metadata refreshes coalesce onto one request.
    await Promise.all([mod.refreshMetadata(), mod.refreshMetadata()]);
    assert.equal(metadataCalls, 1, 'concurrent metadata refreshes coalesce');
  } finally {
    route.path = previousPath;
    globalThis.fetch = realFetch;
  }
});

test('Overview syncs session.guestStatus on poll and guest actions so the global banner stays fresh', () => {
  const overview = source('pages/Overview.svelte');
  assert.match(overview, /function syncDeviceGuests\(next: SessionGuestsStatus \| null\) \{[\s\S]*?deviceGuests = next;\s*session\.guestStatus = next;\s*\}/);
  assert.match(overview, /await api\.sessionGuests\.status\(\)[\s\S]*?syncDeviceGuests\(/);
  assert.match(overview, /syncDeviceGuests\(null\)/);
  assert.match(overview, /<GuestsCard status=\{deviceGuests\} onchange=\{syncDeviceGuests\} \/>/);
});

const { route } = await server.ssrLoadModule('/src/lib/router.svelte.ts');
const { session, heartbeat, refreshLive, fetchSessionStatus, signedOut } = sessionMod;
const settle = () => new Promise(resolve => setImmediate(resolve));

function statusRequests(t) {
  const before = { ...session };
  const path = route.path;
  const calls = [];
  session.state = 'signed-in';
  session.live = null;
  session.assistantAccess = false;
  session.assistantWaiting = false;
  route.path = '/';
  t.after(() => {
    Object.assign(session, before);
    route.path = path;
  });
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (url === '/api/session/status') {
      assert.equal(init.method, 'GET');
      const reply = Promise.withResolvers();
      calls.push({ ...reply, poll: init.headers['X-Rubylight-Poll'] });
      return Response.json(await reply.promise);
    }
    if (url === '/api/auth/status') return Response.json({ authenticated: true, credentials_configured: true });
    if (url === '/api/csrf-token') return Response.json({ csrf_token: 'resumed' });
    if (url === '/api/metadata') return Response.json({});
    if (url === '/api/session-guests') return Response.json({ guests: [], waiting: [] });
    assert.equal(url, '/api/clients/pending');
    return Response.json({ requests: [] });
  });
  return calls;
}

const playing = { activeSessions: 1, appRunning: true, appName: 'Current', assistantAccess: true, assistantWaiting: false };
const older = { activeSessions: 0, appRunning: true, appName: 'Earlier', assistantAccess: false, assistantWaiting: true };

function assertPlaying() {
  assert.deepEqual(session.live, { streams: 1, app: 'Current' });
  assert.equal(liveBadge(session.live).label, 'Live · Current');
  assert.equal(session.assistantWaiting, false);
  assert.equal(session.assistantAccess, true);
}

for (const first of ['heartbeat', 'page']) {
  test(first + ' starts a single status GET shared by the shell and page', async t => {
    const calls = statusRequests(t);
    const start = first === 'heartbeat' ? heartbeat() : fetchSessionStatus();
    await settle();
    const join = first === 'heartbeat' ? fetchSessionStatus() : heartbeat();
    await settle();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].poll, first === 'heartbeat' ? '1' : undefined);
    calls[0].resolve(playing);
    assert.deepEqual(await (first === 'heartbeat' ? join : start), playing);
    await Promise.all([start, join]);
    assertPlaying();
    await heartbeat();
    assert.equal(calls.length, 1);
  });
}

test('forced refresh supersedes a pending page GET even when the older response arrives first', async t => {
  const calls = statusRequests(t);
  const old = fetchSessionStatus();
  const forced = refreshLive(true);
  assert.equal(calls.length, 2);
  assert.equal(calls[1].poll, '1');
  calls[0].resolve(older);
  await settle();
  assert.equal(session.live, null);
  assert.equal(session.assistantWaiting, false);
  const joined = fetchSessionStatus();
  assert.equal(calls.length, 2);
  calls[1].resolve(playing);
  await forced;
  assert.deepEqual(await old, playing);
  assert.deepEqual(await joined, playing);
  assertPlaying();
});

test('late heartbeat rejection cannot clear a newer forced result or its freshness', async t => {
  const calls = statusRequests(t);
  const old = heartbeat();
  await settle();
  const forced = refreshLive(true);
  calls[1].resolve(playing);
  await forced;
  calls[0].reject(new TypeError('closed'));
  await old;
  assertPlaying();
  await heartbeat();
  assert.equal(calls.length, 2);
});

test('a current failure clears the badge silently for the heartbeat and reaches the page', async t => {
  const calls = statusRequests(t);
  session.live = { streams: 1, app: 'Earlier' };
  const poll = refreshLive(true);
  const page = fetchSessionStatus();
  calls[0].reject(new Error('offline'));
  await assert.rejects(page, /offline/);
  await poll;
  assert.equal(session.live, null);
});

test('sign-out discards an outstanding successful heartbeat and both assistant flags', async t => {
  const calls = statusRequests(t);
  const old = heartbeat();
  await settle();
  route.path = '/login';
  session.assistantAccess = true;
  signedOut();
  calls[0].resolve(older);
  await old;
  assert.equal(session.state, 'signed-out');
  assert.equal(session.live, null);
  assert.equal(session.assistantWaiting, false);
  assert.equal(session.assistantAccess, false);
});

test('host restart forces a new GET and a delayed pre-restart game cannot replace it', async t => {
  const calls = statusRequests(t);
  const old = fetchSessionStatus();
  session.reconnecting = true;
  await heartbeat();
  assert.equal(session.reconnecting, false);
  assert.equal(calls.length, 2);
  const resumed = fetchSessionStatus();
  calls[1].resolve(playing);
  await resumed;
  assertPlaying();
  calls[0].resolve(older);
  assert.deepEqual(await old, playing);
  assertPlaying();
});
