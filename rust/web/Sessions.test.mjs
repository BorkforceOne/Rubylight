import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location = new URL('http://localhost/');
globalThis.window = new EventTarget();
const server = await createTestServer();
const { render } = await server.ssrLoadModule('svelte/server');
const { default: Sessions } = await server.ssrLoadModule('/src/pages/Sessions.svelte');
const {
  aStreamEnded,
  bitrateText,
  categoryLabel,
  codecName,
  durationText,
  formatText,
  fpsText,
  lossText,
  matches,
  p95Text,
  pictureText,
  rateText,
  reasonLabel,
  reasonTone,
} = await server.ssrLoadModule('/src/lib/session-history.ts');

const source = (path) => readFileSync(new URL(`./src/${path}`, import.meta.url), 'utf8');

const entry = (changes = {}) => ({
  id: 'stream-1',
  device: 'phone',
  device_name: 'Pixel 9',
  app_id: 3,
  app: 'Portal 2',
  role: 'stream',
  transport: 'moonlight',
  codec: 'hevc',
  width: 2560,
  height: 1440,
  fps: 120,
  hdr: false,
  bitrate_kbps: 50_000,
  requested_bitrate_kbps: 50_000,
  mean_bitrate_kbps: 47_600,
  mean_fps: 119.4,
  p95_fps: 117.8,
  loss_percent: 0.04,
  end_reason: 'ended',
  end_detail: '',
  end_category: null,
  started_unix_ms: 1_700_000_000_000,
  ended_unix_ms: 1_700_003_720_000,
  duration_ms: 3_720_000,
  ...changes,
});

test('a session says how it ended, in words rather than host codes', () => {
  for (const [reason, label, tone] of [
    ['ended', 'Ended', 'neutral'],
    ['failed', 'Failed', 'danger'],
    ['start_failed', 'Could not start', 'warn'],
    ['interrupted', 'Rubylight stopped', 'warn'],
  ]) {
    assert.equal(reasonLabel(reason), label);
    assert.equal(reasonTone(reason), tone);
  }
  // A reason a newer host adds still reads as an end, not a blank cell.
  assert.equal(reasonLabel('paused_by_host'), 'Ended');
  assert.equal(reasonTone('paused_by_host'), 'neutral');
  assert.equal(categoryLabel('encoder'), 'Encoder');
  assert.equal(categoryLabel('driver'), 'Driver');
  assert.equal(categoryLabel(null), '');
});

test('a session shows what it ran: codec, picture, rate and HDR', () => {
  assert.equal(codecName('h264'), 'H.264');
  assert.equal(codecName('hevc'), 'HEVC');
  assert.equal(codecName('av1'), 'AV1');
  assert.equal(codecName('pyrowave'), 'PyroWave');
  assert.equal(codecName(''), 'Unknown video format');
  // The table gives the size, how it was sent, and the frame rate each their own words.
  assert.equal(pictureText(entry()), '2560 × 1440');
  assert.equal(formatText(entry()), 'HEVC');
  assert.equal(formatText(entry({ hdr: true })), 'HEVC, HDR');
  assert.equal(formatText(entry({ codec: '' })), 'Unknown video format');
  assert.equal(rateText(entry()), '119.4 of 120 fps');
  assert.equal(rateText(entry({ fps: 0 })), '119.4 fps');
  assert.equal(rateText(entry({ mean_fps: 0 })), '–');
  assert.equal(fpsText(119.44), '119.4 fps');
  assert.equal(fpsText(0), '–');
});

test('bitrate, loss and duration read as measured, not as the request', () => {
  assert.equal(bitrateText(entry()), '47.6 Mbps');
  // A start that never sent a byte has no rate, not the negotiated one.
  assert.equal(bitrateText(entry({ mean_bitrate_kbps: 0, bitrate_kbps: 0 })), '–');
  assert.equal(
    bitrateText(entry({ mean_bitrate_kbps: 0, bitrate_kbps: 20_000 })),
    '20.0 of 50.0 Mbps'
  );
  // The network held the encoder below the rate the stream asked for: both
  // figures are shown, and an entry saved before the request was recorded
  // still reads as its single rate.
  assert.equal(
    bitrateText(entry({ bitrate_kbps: 40_000, requested_bitrate_kbps: 80_000 })),
    '47.6 of 80.0 Mbps'
  );
  assert.equal(
    bitrateText(entry({ mean_bitrate_kbps: 0, bitrate_kbps: 40_000, requested_bitrate_kbps: 80_000 })),
    '40.0 of 80.0 Mbps'
  );
  assert.equal(
    bitrateText(entry({ bitrate_kbps: 40_000, requested_bitrate_kbps: 0 })),
    '47.6 Mbps'
  );
  assert.equal(lossText(entry()), '0.04%');
  assert.equal(lossText(entry({ loss_percent: 1.84 })), '1.8%');
  assert.equal(lossText(entry({ loss_percent: 0 })), '0.0%');
  // A client that reported no FEC blocks did not report "no loss".
  assert.equal(lossText(entry({ loss_percent: null })), '–');
  assert.equal(durationText(entry()), '1 h 2 min');
  assert.equal(durationText(entry({ duration_ms: 45_000 })), '45 s');
  assert.equal(durationText(entry({ duration_ms: 0 })), '–');
});

test('p95 shows only where the host has a 5% tail to report', () => {
  assert.equal(p95Text(117.8), '117.8');
  // Fewer than 20 sampled seconds: the lead-in shows no figure.
  assert.equal(p95Text(0), '–');
  // A start that never ran carries no picture either.
  assert.equal(pictureText(entry({ width: 0, height: 0, fps: 0 })), '–');
});

test('the search finds a device, a game, a codec or a reason, in any case', () => {
  const session = entry({ end_reason: 'failed', end_category: 'encoder' });
  assert.ok(matches(session, ''));
  assert.ok(matches(session, '  '));
  assert.ok(matches(session, 'pixel'));
  assert.ok(matches(session, 'PORTAL'));
  assert.ok(matches(session, 'hevc'));
  assert.ok(matches(session, 'failed'));
  assert.ok(matches(session, 'encoder'));
  assert.ok(!matches(session, 'xbox'));
});

test('Sessions is a page of its own under Advanced, polling the live streams every 2 s', () => {
  const nav = source('lib/navigation.ts');
  const advanced = nav.slice(nav.indexOf('export const advanced'));
  assert.match(advanced, /path: '\/sessions',\s*label: 'Sessions'/);
  const app = source('App.svelte');
  assert.match(app, /Sessions: \(\) => import\('\.\/pages\/Sessions\.svelte'\),/);
  assert.match(app, /route\.path === '\/sessions'\) return 'Sessions';/);
});

test('the page reads the history once and the live streams through the shared poll', () => {
  const page = source('pages/Sessions.svelte');
  // The history poll is also the first load; both stop with the page.
  assert.match(page, /poll\(loadHistory, 15_000\)/);
  assert.match(page, /poll\(refreshStreams, 2000\)/);
  assert.match(page, /api\.sessions\.history\(\)/);
  assert.match(page, /api\.sessions\.streams\(\)/);
  // The caps come from the host's reply, so the subtitle cannot drift from the store.
  assert.match(page, /up to the last \$\{caps\.limit\}, kept for \$\{caps\.days\} days/);
  // A newer response must not be overwritten by an older one.
  assert.match(page, /const id = \+\+latest;[\s\S]*?if \(id !== latest\) return;/);
  // The history table explains its two unusual figures, and shows each only where there is one.
  assert.match(page, /5% low is the frame rate the slowest 5% of sampled seconds ran at or below/);
  assert.match(page, /Lost is the share of\s+the video the device reported missing/);
  assert.match(page, /\{#if p95Text\(entry\.p95_fps\) !== '–'\}<span class="sub">5% low \{p95Text\(entry\.p95_fps\)\}<\/span>\{\/if\}/);
  assert.match(page, /\{#if lossText\(entry\) !== '–'\}<span class="sub">\{lossText\(entry\)\} lost<\/span>\{\/if\}/);
  // Its rows lead with the game's cover, and become labelled blocks on a phone.
  assert.match(page, /<Table caption="Ended stream sessions" stack>/);
  assert.match(page, /<GameLabel name=\{entry\.app \|\| 'No game'\} \{apps\}>\{entry\.device_name \|\| 'Unknown device'\}<\/GameLabel>/);
  for (const label of ['Ended', 'Length', 'Picture', 'Frame rate', 'Bitrate', 'How it ended']) {
    assert.match(page, new RegExp(`data-label="${label}"`), label);
  }
});

test('a stream that ends while the page is open reloads the history at once', () => {
  const stream = (uuid, changes = {}) => ({ uuid, state: 'RUNNING', ...changes });
  assert.equal(aStreamEnded(null, [stream('phone')]), false);
  assert.equal(aStreamEnded([], [stream('phone')]), false);
  assert.equal(aStreamEnded([stream('phone')], [stream('phone')]), false);
  // A new stream is not an ended one.
  assert.equal(aStreamEnded([stream('phone')], [stream('phone'), stream('tv')]), false);
  // The stream the page showed is gone.
  assert.equal(aStreamEnded([stream('phone')], []), true);
  assert.equal(aStreamEnded([stream('phone'), stream('tv')], [stream('tv')]), true);
  // A stopping stream is still the row the page shows: nothing reloads yet.
  assert.equal(aStreamEnded([stream('phone')], [stream('phone', { state: 'STOPPING' })]), false);
  assert.equal(aStreamEnded([stream('phone'), stream('tv')], [stream('phone')]), true);
  const page = source('pages/Sessions.svelte');
  assert.match(page, /const ended = aStreamEnded\(streams, next\);/);
  assert.match(page, /if \(ended\) void marked\(loadHistory\);/);
  // The slower tick covers a history write that lands after the immediate one.
  assert.match(page, /stopHistory\(\);/);
  assert.match(page, /stopStreams\(\);/);
});

test('Sessions draws its title, history and search box without a host, and no empty live section', () => {
  const out = render(Sessions, { props: {} }).body;
  assert.match(out, /<h1[^>]*>Sessions<\/h1>/);
  assert.match(out, /Loading the session history/);
  // With nothing live there is nothing to say; a failed read still shows, with its Retry.
  assert.doesNotMatch(out, /Live now/);
  assert.match(source('pages/Sessions.svelte'),
    /\{#if streamsError \|\| others\.length\}\s*<Panel title=\{staged\.length \? 'Other connections' : 'Live now'\} flush>\s*\{#if streamsError\}[\s\S]*?<LoadState error=\{streamsError\}[^\n]*onretry=\{refreshStreams\}/);
  assert.match(out, /<input type="search" aria-label="Search sessions" placeholder="Search a device or game"/);
});
