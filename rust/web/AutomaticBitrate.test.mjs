// Browser Auto uses this PC's recent inbound data. No player preference or network probe.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location ??= new URL('http://localhost/');
const server = await createTestServer();
const { AutoBitrate, incomingKbps } = await server.ssrLoadModule('/src/lib/webrtc/automatic.ts');
const { ConsoleStream } = await server.ssrLoadModule('/src/lib/webrtc/client.ts');
const { bitrateOptionsFor } = await server.ssrLoadModule('/src/play/play-picture.ts');

const pair = { type: 'candidate-pair', id: 'to-pc', state: 'succeeded', nominated: true };
const transport = { type: 'transport', selectedCandidatePairId: pair.id };
function report(i, { capacity, lost = 0, drops = 0, bytes = 1250000, decode = 0.1 } = {}) {
  return [transport, { ...pair, availableIncomingBitrate: capacity }, {
    type: 'inbound-rtp', kind: 'video', bytesReceived: i * bytes, framesDecoded: i * 60,
    framesDropped: i * drops, packetsReceived: i * (100 - lost), packetsLost: i * lost,
    totalDecodeTime: i * decode,
  }];
}

function measured(options, seconds = 10, now = 10000) {
  const auto = new AutoBitrate();
  for (let i = 0; i <= seconds; i++) auto.sample(report(i, options), now + (i - seconds) * 1000, 30000);
  return auto;
}

test('only an unambiguous active inbound estimate can stand for this connection', () => {
  const active = { ...pair, availableIncomingBitrate: 24000000 };
  const old = { ...pair, id: 'old', availableIncomingBitrate: 5000000 };
  assert.equal(incomingKbps([active, old, transport]), 24000);
  assert.equal(incomingKbps([active]), 24000);
  assert.equal(incomingKbps([active, old]), null);
  assert.equal(incomingKbps([active, old, transport, { ...transport, selectedCandidatePairId: 'old' }]), null);
  assert.equal(incomingKbps([{ ...pair, availableOutgoingBitrate: 5000000 }]), null);
  for (const availableIncomingBitrate of [Infinity, NaN, -1000, 0]) {
    assert.equal(incomingKbps([{ ...pair, availableIncomingBitrate }]), null);
  }
});

test('a fresh estimate leaves headroom for bursts and is consumed just once', () => {
  const available = { capacity: 24000000 };
  const auto = measured(available);
  assert.equal(auto.start(30000, 11000), 16000);
  assert.equal(auto.start(30000, 12000), 30000);
  assert.equal(measured(available, 4).start(30000, 11000), 30000);
  assert.equal(measured(available).start(30000, 310001), 30000);
  assert.equal(measured(available).start(12000, 11000), 12000);
  assert.equal(measured({ capacity: 6000000, bytes: 100000 }).start(30000, 11000), 10000);
  assert.equal(measured({ capacity: 6000000, bytes: 3000000 }).start(30000, 11000), 24000);
});

test('low throughput alone, short loss and local playback trouble do not imply congestion', () => {
  const loss = { lost: 3 };
  assert.equal(measured({}).start(30000, 11000), 30000);
  assert.equal(measured(loss, 9).start(30000, 11000), 30000);
  assert.equal(measured(loss).start(30000, 11000), 24000);
  assert.equal(measured({ ...loss, drops: 1 }).start(30000, 11000), 30000);
  assert.equal(measured({ ...loss, decode: 1.5 }).start(30000, 11000), 30000);
  const recovered = measured(loss);
  for (let i = 11; i <= 21; i++) recovered.sample(report(i), i * 1000, 30000);
  assert.equal(recovered.start(30000, 22000), 30000);
});

test('only a successful measured Auto launch announces the lower rate and updates its menu label', async (t) => {
  for (const [name, value] of Object.entries({
    MediaStream: class {}, RTCRtpReceiver: { getCapabilities: () => ({ codecs: [{ mimeType: 'video/H264' }] }) },
  })) {
    const saved = Object.getOwnPropertyDescriptor(globalThis, name);
    Object.defineProperty(globalThis, name, { configurable: true, value });
    t.after(() => saved ? Object.defineProperty(globalThis, name, saved) : delete globalThis[name]);
  }
  const choice = { codec: 'h264', width: 1920, height: 1080, fps: 60 };
  for (const [fixed, listed, fail, expected] of [[undefined, true, false, 16000], [50000, true, false, 50000],
    [undefined, false, false, 30000], [undefined, true, true, 16000]]) {
    const stream = new ConsoleStream({ on() {}, closed: true });
    stream.capabilities = { videoModes: [{ ...choice, codecs: ['h264'], frameRates: [60], defaultBitrateKbps: 30000 }],
      extensions: { input: { label: 'input', version: 1, keyboard: true, mouse: true } },
      bitratesKbps: listed ? [10000, 30000, 50000] : undefined };
    stream.auto = measured({ capacity: 24000000 }, 10, performance.now());
    const notices = [];
    stream.onautobitrate = (kbps) => notices.push(kbps);
    stream.connectStream = async (_, plan) => {
      assert.equal(plan.bitrateKbps, expected);
      if (fail) throw new Error('Rejected');
      stream.pc = {};
    };
    const start = stream.start('1', { ...choice, bitrateKbps: fixed }, { play: async () => {} }, () => {});
    if (fail) await assert.rejects(start, /Rejected/);
    else await start;
    assert.deepEqual(notices, !fail && !fixed && listed ? [16000] : []);
    if (notices.length) {
      assert.equal(bitrateOptionsFor([10000], [{ ...choice, frameRates: [60], bitrateKbps: 30000 }], choice, notices[0])[0].label, 'Automatic (16 Mbps)');
    }
  }
});
