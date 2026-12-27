import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

const server = await createTestServer();
const { streamed, gameActivity, recentClips } = await server.ssrLoadModule('/src/components/library/game-activity.ts');
const { pauseOffer, canPauseAndPlay } = await server.ssrLoadModule('/src/components/library/app.ts');
await server.close();

const now = Date.now();
const entry = (from, to, extra) => ({
  app: 'Horizon', started_unix_ms: now - from, ended_unix_ms: now - to,
  duration_ms: from - to, role: 'stream', end_reason: 'ended', ...extra,
});

test('launcher time wins, and overlapping screens count only once in recent playtime', () => {
  const games = [
    entry(42_000, 10_000), entry(30_000, 20_000), entry(70_000, 40_000),
    entry(72_000, 23_000, { app: 'Other' }), entry(90_000, 0, { role: 'work' }),
    entry(100_000, 50_000, { end_reason: 'start_failed' }), entry(5_000, 0),
  ];
  assert.equal(streamed(games, 'Horizon'), 65_000);
  assert.equal(streamed(games, 'Unknown'), 0);
  assert.equal(gameActivity({ name: 'Horizon' }, games)[0].text, '1 min streamed recently');
  const facts = gameActivity({ name: 'Horizon', 'playtime-minutes': 100 }, games);
  assert.deepEqual(facts.map(f => f.text), ['1 h 40 min played', 'Last played just now']);
  assert.deepEqual(gameActivity({ name: 'No history' }, []), []);
});

test('Home clips come from the last successful stream, including its final save only', () => {
  const clip = (ago, app = 'Horizon') => ({ app_title: app, created_unix_ms: now - ago });
  const clips = [clip(3000, 'Different'), clip(9900), clip(43_000), clip(99_000), clip(-60_000)];
  const entries = [entry(1000, 0, { end_reason: 'start_failed' }), entry(64_000, 20_000)];
  assert.deepEqual(recentClips(clips, entries, now), clips.slice(1, 3));
  assert.deepEqual(recentClips(clips, entries, now + 86_400_000), []);
  assert.deepEqual(recentClips(clips, [], now), []);
});

test('only an idle matching launch can offer to pause and play a second installed game', () => {
  const host = { appRunning: true, activeSessions: 0, appName: 'Horizon', launch: 'start1' };
  const state = { app_title: 'Horizon', pause_and_play: 'start1', state: 'ready' };
  const offer = pauseOffer(host, state);
  assert.deepEqual(pauseOffer({ ...host, launch: 'quit-receipt', generation: 'start1' }, state), offer);
  assert.equal(offer.game, 'Horizon');
  assert.equal(offer.state, 'ready');
  assert.deepEqual(pauseOffer(host, { ...state, state: 'suspended' }),
    { game: 'Horizon', generation: 'start1', state: 'suspended' });
  assert.equal(pauseOffer({ ...host, activeSessions: 1 }, state), null);
  assert.equal(pauseOffer(host, { ...state, pause_and_play: 'start2' }), null);
  assert.equal(pauseOffer(host, { ...state, app_title: 'Other' }), null);
  assert.equal(pauseOffer(host, { ...state, state: 'refused' }), null);
  assert.equal(pauseOffer(host), null);
  const target = { uuid: 'b', name: 'New', cmd: 'new.exe' };
  assert(canPauseAndPlay(target, offer));
  assert(!canPauseAndPlay({ ...target, 'not-installed': true }, offer));
  assert(!canPauseAndPlay({ ...target, cmd: '' }, offer));
  assert(!canPauseAndPlay(target, null));
});
