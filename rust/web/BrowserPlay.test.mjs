// What a player notices in a browser stream that the wire alone does not show: keys that stay
// down and rumble that lasts.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

globalThis.location ??= new URL('http://localhost/');
const server = await createTestServer();
const input = await server.ssrLoadModule('/src/lib/webrtc/input.ts');
const client = await server.ssrLoadModule('/src/lib/webrtc/client.ts');
const guest = await server.ssrLoadModule('/src/lib/webrtc/guest.ts');
const gamepad = await server.ssrLoadModule('/src/lib/webrtc/gamepad.ts');
const { createSurfaceInput } = await server.ssrLoadModule('/src/lib/webrtc/surface-input.ts');

const { default: Stream } = await server.ssrLoadModule('/src/pages/Stream.svelte');
const { render } = await server.ssrLoadModule('svelte/server');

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

test('on a Mac, Command lets go of the keys macOS keeps quiet about, and Caps Lock is one press', () => {
  const typed = (appleKeyboard) => {
    const sent = [];
    const controls = createSurfaceInput({
      isActive: () => true,
      getSurface: () => undefined,
      getStream: () => ({ send: (message) => sent.push([message.code, message.down]), releaseAll() {} }),
      appleKeyboard,
    });
    const press = (code, down) => controls.key({ code, preventDefault() {} }, down);
    return { sent, press, controls };
  };

  const mac = typed(true);
  mac.press('ShiftLeft', true);
  mac.press('KeyA', true);
  mac.press('KeyA', false);
  mac.press('MetaLeft', true);
  mac.press('KeyC', true);
  mac.press('KeyC', true);
  // The browser never says that C went up.
  mac.press('MetaLeft', false);
  assert.deepEqual(mac.sent.slice(-2), [['MetaLeft', false], ['KeyC', false]]);
  assert.equal(mac.sent.filter(([code]) => code === 'ShiftLeft').length, 1, 'Shift is still down');
  assert.equal(mac.sent.filter(([code, down]) => code === 'KeyA' && !down).length, 1, 'A went up once');
  mac.sent.length = 0;
  mac.press('MetaLeft', true);
  mac.press('MetaLeft', false);
  assert.deepEqual(mac.sent, [['MetaLeft', true], ['MetaLeft', false]]);

  // Caps Lock on, then off.
  mac.sent.length = 0;
  mac.press('CapsLock', true);
  mac.press('CapsLock', false);
  assert.deepEqual(mac.sent, [['CapsLock', true], ['CapsLock', false], ['CapsLock', true], ['CapsLock', false]]);

  // What the host already let go of when the page lost the focus is not let go of again.
  mac.press('KeyW', true);
  mac.controls.resetButtons();
  mac.sent.length = 0;
  mac.press('MetaRight', false);
  assert.deepEqual(mac.sent, [['MetaRight', false]]);

  // Everywhere else the browser reports every key itself.
  const other = typed(false);
  other.press('MetaLeft', true);
  other.press('KeyC', true);
  other.press('MetaLeft', false);
  other.press('CapsLock', true);
  assert.deepEqual(other.sent, [['MetaLeft', true], ['KeyC', true], ['MetaLeft', false], ['CapsLock', true]]);
});

test('a rumble lasts until the host changes it, the pad goes or the stream ends', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const motors = () => ({ played: [], stopped: 0, async playEffect(_, effect) { this.played.push([effect.strongMagnitude, effect.duration]); }, async reset() { this.stopped++; } });
  const pads = [{ vibrationActuator: motors() }, { vibrationActuator: motors() }];
  const [first, second] = pads.map((pad) => pad.vibrationActuator);
  const real = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { getGamepads: () => pads } });
  t.after(() => Object.defineProperty(globalThis, 'navigator', real));
  let connected = true;
  const say = (controllerId, strongMagnitude) => gamepad.rumble(JSON.stringify({ v: 2, type: 'rumble', controllerId, strongMagnitude, weakMagnitude: 0 }), () => connected);

  // The host sends a rumble once; each effect is followed by the next before it ends.
  say(0, 0.5);
  pass(t, 4000);
  assert.ok(first.played.length * first.played[0][1] > 4000, `${first.played.length} effects`);
  assert.ok(first.played.every(([strong]) => strong === 0.5));

  // A stronger one takes its place, and the other pad rumbles on its own.
  first.played.length = 0;
  say(0, 1);
  say(1, 0.25);
  pass(t, 2000);
  assert.ok(first.played.every(([strong]) => strong === 1));
  say(0, 0);
  assert.equal(first.stopped, 1);
  first.played.length = 0;
  second.played.length = 0;
  pass(t, 2000);
  assert.deepEqual(first.played, []);
  assert.ok(second.played.length >= 2);

  // Nothing can end it while the connection is down.
  connected = false;
  second.played.length = 0;
  pass(t, 2000);
  assert.deepEqual(second.played, []);
  connected = true;
  pass(t, 1000);
  assert.ok(second.played.length > 0);

  gamepad.stopRumble();
  assert.equal(second.stopped, 1);
  second.played.length = 0;
  pass(t, 2000);
  assert.deepEqual(second.played, []);
});

test('the Stream page offers full screen only where the browser has it', () => {
  // An iPhone's browsers have none, as here: the button did nothing there.
  assert.doesNotMatch(render(Stream).body, /Full screen/);
});

test('a guest’s page waits for the host’s stream as long as the link works, and gives up on a lost connection', () => {
  const none = guest.ending({ type: 'error', code: 'not-streaming', message: 'The host is not streaming right now. This page joins when the stream starts.' });
  const lost = guest.ending({});
  const rejoins = new guest.Rejoins();
  assert.deepEqual([1, 2, 3, 4, 5].map(() => rejoins.next(none)), [5000, 10_000, 20_000, 30_000, 30_000]);
  // An hour before the host starts.
  for (let i = 0; i < 120; i++) assert.equal(rejoins.next(none), 30_000);
  // Then the stream runs, but this guest cannot reach it.
  for (let i = 0; i < guest.LOST_MAX; i++) assert.equal(rejoins.next(lost), 30_000);
  assert.equal(rejoins.next(lost), null);
  // Join again starts over.
  assert.equal(rejoins.next(lost), 5000);
  rejoins.reset();
  assert.equal(rejoins.next(guest.ending({ type: 'ended', reason: 'kicked', message: 'Gone' })), null);
});

test('a second finger neither moves the pointer nor lets go of a drag', (t) => {
  const real = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const surface = { focus() {}, setPointerCapture() {} };
  Object.defineProperty(globalThis, 'document', { configurable: true, writable: true, value: { activeElement: surface } });
  t.after(() => (real ? Object.defineProperty(globalThis, 'document', real) : delete globalThis.document));
  const sent = [];
  const controls = createSurfaceInput({
    isActive: () => true,
    getSurface: () => surface,
    getVideo: () => ({ videoWidth: 1000, videoHeight: 1000 }),
    getVideoRect: () => ({ read: () => ({ left: 0, top: 0, width: 1000, height: 1000 }) }),
    getTargetSize: () => null,
    getPointerLocked: () => false,
    getPointerLockPref: () => false,
    getStream: () => ({ send: (message) => sent.push(message), releaseAll() {} }),
    appleKeyboard: false,
  });
  const touch = (type, finger, clientX, buttons) =>
    controls.pointer({ type, pointerType: 'touch', pointerId: finger, isPrimary: finger === 1, clientX, clientY: 0, buttons, preventDefault() {} });
  touch('pointerdown', 1, 100, 1);
  touch('pointerdown', 2, 900, 1);
  touch('pointermove', 2, 800, 1);
  touch('pointerup', 2, 800, 0);
  touch('pointermove', 1, 200, 1);
  touch('pointerup', 1, 200, 0);
  assert.deepEqual(sent.filter((message) => message.type === 'mouse-position').map((message) => message.x), [0.1, 0.2, 0.2]);
  assert.deepEqual(sent.filter((message) => message.type === 'mouse-button').map((message) => message.down), [true, false]);
  // Nor does a second finger the browser takes away.
  for (const file of ['./src/pages/Stream.svelte', './src/guest/Guest.svelte', './src/play/Play.svelte']) {
    assert.match(readFileSync(new URL(file, import.meta.url), 'utf8'), /onpointercancel=\{\(event\) => event\.isPrimary && pressed\(0\)\}/, file);
  }
});
