// What a player notices in a browser stream that the wire alone does not show: keys that stay
// down, rumble that lasts, and starts that follow each other quickly.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location ??= new URL('http://localhost/');
const server = await createTestServer();
const input = await server.ssrLoadModule('/src/lib/webrtc/input.ts');
const client = await server.ssrLoadModule('/src/lib/webrtc/client.ts');
const guest = await server.ssrLoadModule('/src/lib/webrtc/guest.ts');

/** A data channel that keeps what was sent. */
const channel = () => ({ readyState: 'open', bufferedAmount: 0, sent: [], send(data) { this.sent.push(JSON.parse(data)); }, close() {} });
const key = (code, down) => ({ v: 1, type: 'key', code, down });
/** Lets mocked time go by in steps, so a timer that sets itself again keeps its pace. */
const pass = (t, ms, step = 10) => {
  for (; ms > 0; ms -= step) t.mock.timers.tick(step);
};

test('a page that holds a key or button says it is there, and stops once it lets go', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const alive = { v: 1, type: 'mouse-move', dx: 0, dy: 0 };
  // The host lets go of everything after two seconds of silence.
  assert.ok(input.HOLD_ALIVE_MS * 3 < 2000);
  const pages = {
    console: new client.ConsoleStream({ onclose: null, closeReason: '' }),
    guest: new guest.GuestStream({ send() {}, close() {} }),
  };
  for (const [name, stream] of Object.entries(pages)) {
    const sent = channel();
    stream.input = sent;
    pass(t, 5000);
    assert.deepEqual(sent.sent, [], `${name}: nothing is held`);

    stream.send({ v: 1, type: 'mouse-button', button: 2, down: true });
    stream.send(key('KeyW', true));
    pass(t, 2000);
    assert.deepEqual(sent.sent.slice(2), Array(4).fill(alive), name);

    // One of the two is still held.
    stream.send(key('KeyW', false));
    sent.sent.length = 0;
    pass(t, input.HOLD_ALIVE_MS);
    assert.deepEqual(sent.sent, [alive], name);

    stream.releaseAll();
    assert.deepEqual(sent.sent.at(-1), { v: 1, type: 'mouse-button', button: 2, down: false }, name);
    sent.sent.length = 0;
    pass(t, 5000);
    assert.deepEqual(sent.sent, [], `${name}: everything was let go`);
  }
});
