import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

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
