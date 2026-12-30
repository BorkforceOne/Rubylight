// Browser playback in the isolated Mac console. Never write desktop pixels to disk.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const [url, codec, seconds, ready, hover] = process.argv.slice(2);

async function check(browser) {
  const page = await browser.newPage({ignoreHTTPSErrors: true, locale: 'en-US'});
  page.setDefaultTimeout(10000);
  page.on('pageerror', error => console.error(error.stack));
  await page.addInitScript(() => {
    window.peers = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(...args) { super(...args); window.peers.push(this); }
    };
  });
  const button = name => page.getByRole('button', {name, exact: true});
  await page.goto(url + '/login');
  await page.getByLabel('Username', {exact: true}).fill('test');
  await page.getByLabel('Password', {exact: true}).fill('rust-smoke-only');
  await button('Sign in').click();
  await page.waitForURL(u => u.pathname !== '/login');
  await page.goto(url + '/stream');
  await button('Connect').click();
  await button('Stream settings').click();
  for (const [label, wanted] of [['Codec', codec], ['Resolution', '720'], ['Frame rate', '60']]) {
    const field = page.getByLabel(label, {exact: true});
    const options = await field.locator('option').allInnerTexts();
    const choice = options.find(s => s.includes(wanted));
    assert.ok(choice, `${label} has no ${wanted} among ${options}`);
    await field.selectOption({label: choice});
  }
  await button('Stream Desktop').click();
  await page.waitForFunction(() => document.querySelector('video')?.videoWidth, null, {timeout: 20000});
  const sample = () => page.evaluate(async () => {
    const result = {};
    for (const peer of window.peers) {
      const stats = await peer.getStats();
      for (const row of stats.values()) {
        if (row.type !== 'inbound-rtp') continue;
        if (row.kind === 'video') Object.assign(result, {codec: stats.get(row.codecId)?.mimeType, decoded: row.framesDecoded, fps: row.framesPerSecond,
          lost: row.packetsLost, dropped: row.framesDropped, jitter: row.jitter, width: row.frameWidth, height: row.frameHeight});
        if (row.kind === 'audio') Object.assign(result, {energy: row.totalAudioEnergy, samples: row.totalSamplesReceived});
      }
    }
    return result;
  });
  require('node:fs').writeFileSync(ready, 'playing');
  await page.waitForTimeout(1500);
  // Unlocked absolute moves only. No button or keyboard events.
  const box = await page.locator('video').boundingBox();
  const width = Math.min(box.width, box.height * 16 / 9);
  for (const fraction of [-0.1, 0.1]) {
    await page.mouse.move(box.x + box.width / 2 + fraction * width, box.y + box.height / 2);
    await page.waitForTimeout(300);
  }
  assert.ok(require('node:fs').existsSync(hover), 'test window did not see both pointer positions');
  const first = await sample();
  await page.waitForTimeout(Number(seconds) * 1000);
  const last = await sample();
  console.log(codec, {first, last});
  assert.equal(last.codec, codec === 'HEVC' ? 'video/H265' : 'video/H264');
  assert.equal(last.height, 720);
  assert.ok(last.decoded - first.decoded > 50 * Number(seconds), 'fewer than 50 pictures per second');
  assert.ok(last.samples > first.samples && last.energy > first.energy, 'no calibration signal');
}

(async () => {
  const browser = await chromium.launch({args: ['--enable-gpu', '--allow-loopback-in-peer-connection', '--autoplay-policy=no-user-gesture-required']});
  try { await check(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
