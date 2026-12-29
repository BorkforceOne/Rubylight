import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

// What waits for a quiet moment: the pages loaded ahead of a visit (lib/idle.ts).

const server = await createTestServer();
const { savesData, whenIdle } = await server.ssrLoadModule('/src/lib/idle.ts');
const settle = () => new Promise((resolve) => setImmediate(resolve));

/** A browser whose idle moments the test hands out. */
function browser(t) {
  const waiting = new Map();
  let id = 0;
  globalThis.requestIdleCallback = (task) => (waiting.set(++id, task), id);
  globalThis.cancelIdleCallback = (gone) => waiting.delete(gone);
  t.after(() => {
    delete globalThis.requestIdleCallback;
    delete globalThis.cancelIdleCallback;
  });
  return {
    waiting,
    async rest() {
      const [[key, task]] = waiting;
      waiting.delete(key);
      task();
      await settle();
    },
  };
}

test('one task runs in each idle moment, in order', async (t) => {
  const b = browser(t);
  const ran = [];
  whenIdle(['a', 'b'].map((name) => async () => ran.push(name)));
  assert.deepEqual(ran, []);
  await b.rest();
  assert.deepEqual(ran, ['a']);
  await b.rest();
  assert.deepEqual(ran, ['a', 'b']);
  assert.equal(b.waiting.size, 0);
});

test('stopping calls off what waits, also while a task is under way', async (t) => {
  const b = browser(t);
  const ran = [];
  whenIdle([async () => ran.push('never')])();
  assert.equal(b.waiting.size, 0);
  let finish;
  const stop = whenIdle([() => new Promise((resolve) => (finish = resolve)), async () => ran.push('never')]);
  await b.rest();
  stop();
  finish();
  await settle();
  assert.equal(b.waiting.size, 0);
  assert.deepEqual(ran, []);
});

test('a task that fails ends the row quietly', async (t) => {
  const b = browser(t);
  const ran = [];
  whenIdle([async () => { throw new Error('gone'); }, async () => ran.push('never')]);
  await b.rest();
  assert.equal(b.waiting.size, 0);
  assert.deepEqual(ran, []);
});

test('without idle callbacks (Safari) a short wait takes their place, and can be stopped', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const ran = [];
  whenIdle([async () => ran.push('a')]);
  const stop = whenIdle([async () => ran.push('never')]);
  stop();
  assert.deepEqual(ran, []);
  t.mock.timers.tick(1000);
  await settle();
  assert.deepEqual(ran, ['a']);
});

test('nothing loads ahead for a browser that saves data, by its own switch or the system’s', (t) => {
  const own = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  const browse = (connection, reduced) => {
    Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { connection } });
    globalThis.matchMedia = (query) => ({ matches: reduced && query === '(prefers-reduced-data: reduce)' });
    return savesData();
  };
  t.after(() => {
    if (own) Object.defineProperty(globalThis, 'navigator', own);
    else delete globalThis.navigator;
    delete globalThis.matchMedia;
  });
  assert.equal(browse({ saveData: true }, false), true);
  assert.equal(browse({ saveData: false }, true), true);
  // Firefox and Safari have no connection to ask.
  assert.equal(browse(undefined, true), true);
  assert.equal(browse(undefined, false), false);
  assert.equal(browse({ saveData: false }, false), false);
});
