import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

// The console's Back and Forward buttons against a "leave this page?" guard. A small fake browser
// keeps the history entries; a traversal (Back, Forward, history.go) is queued and delivered by
// `deliver()`, as a real browser delivers it later, so the order of events is under the test's control.

const server = await createTestServer();
const wait = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A fresh router module over a fake history that holds `paths`, positioned at `at`. */
async function browser(paths, at) {
  const entries = paths.map((path, i) => ({ url: path, state: { rubylightIndex: i } }));
  let cursor = at;
  const queue = [];
  const window = new EventTarget();
  window.scrollTo = () => {};
  const here = () => entries[cursor];
  globalThis.window = window;
  globalThis.document = { getElementById: () => null, querySelectorAll: () => [] };
  globalThis.matchMedia = () => ({ matches: true });
  Object.defineProperty(globalThis, 'location', {
    configurable: true,
    get: () => new URL(here().url, 'http://localhost'),
  });
  globalThis.history = {
    get state() {
      return here().state;
    },
    pushState(state, _title, url) {
      entries.splice(cursor + 1, entries.length, { url, state });
      cursor++;
    },
    replaceState(state, _title, url) {
      entries[cursor] = { url: url ?? here().url, state };
    },
    go(delta) {
      queue.push(delta);
    },
  };
  server.moduleGraph.invalidateAll();
  const router = await server.ssrLoadModule('/src/lib/router.svelte.ts');
  const popstate = () => {
    const event = new Event('popstate');
    event.state = here().state;
    window.dispatchEvent(event);
  };
  const api = {
    router,
    /** The user presses Back / Forward: queued like any traversal. */
    back: () => queue.push(-1),
    forward: () => queue.push(1),
    /** The browser carries out the oldest queued traversal. */
    deliver() {
      const next = cursor + queue.shift();
      if (next < 0 || next >= entries.length) return;
      cursor = next;
      popstate();
    },
    async flush() {
      await wait();
      while (queue.length) {
        api.deliver();
        await wait();
      }
    },
    address: () => location.pathname,
    shown: () => router.route.path,
    entries: () => entries.map((entry) => entry.url),
  };
  return api;
}

/** A guard that stays open until the test answers; counts how often it was asked. */
function dialog(router) {
  const asked = [];
  let answer;
  router.guardNavigation((to) => {
    asked.push(to);
    return new Promise((resolve) => (answer = resolve));
  });
  return {
    asked,
    answer: async (leave) => {
      answer(leave);
      await wait();
    },
  };
}

const inStep = (b) => assert.equal(b.address(), b.shown(), 'the address names the page that is shown');

test('Back with the dialog open, then stay: the page and the address stay where they were', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  const d = dialog(b.router);
  b.back();
  b.deliver();
  await wait();
  assert.deepEqual(d.asked, ['/b']);
  await d.answer(false);
  await b.flush();
  assert.equal(b.shown(), '/c');
  inStep(b);
  assert.deepEqual(d.asked, ['/b']);
});

test('Back with the dialog open, then leave: the page follows the address', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  const d = dialog(b.router);
  b.back();
  b.deliver();
  await wait();
  await d.answer(true);
  await b.flush();
  assert.equal(b.shown(), '/b');
  inStep(b);
  assert.equal(d.asked.length, 1);
});

test('Back twice quickly asks once; stay returns to the page shown, leave follows the last Back', async () => {
  for (const leave of [false, true]) {
    const b = await browser(['/a', '/b', '/c'], 2);
    const d = dialog(b.router);
    b.back();
    b.back();
    b.deliver();
    await wait();
    b.deliver();
    await wait();
    await d.answer(leave);
    await b.flush();
    assert.equal(b.shown(), leave ? '/a' : '/c');
    inStep(b);
    assert.equal(d.asked.length, 1);
  }
});

test('Forward after stay asks once about the next page and follows the answer', async () => {
  for (const leave of [false, true]) {
    const b = await browser(['/a', '/b', '/c', '/d'], 2);
    const d = dialog(b.router);
    b.back();
    b.deliver();
    await wait();
    await d.answer(false);
    await b.flush();
    b.forward();
    await b.flush();
    assert.deepEqual(d.asked, ['/b', '/d']);
    await d.answer(leave);
    await b.flush();
    assert.equal(b.shown(), leave ? '/d' : '/c');
    inStep(b);
    assert.equal(d.asked.length, 2);
  }
});

test('Back pressed while a link opened the dialog: stay returns to the page shown', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  const d = dialog(b.router);
  b.router.navigate('/z');
  await wait();
  b.back();
  b.deliver();
  await wait();
  assert.deepEqual(d.asked, ['/z']);
  await d.answer(false);
  await b.flush();
  assert.equal(b.shown(), '/c');
  inStep(b);
  assert.equal(d.asked.length, 1);
});

test('Back pressed while a link opened the dialog: leave follows the Back, not the link', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  const d = dialog(b.router);
  b.router.navigate('/z');
  await wait();
  b.back();
  b.deliver();
  await wait();
  await d.answer(true);
  await b.flush();
  assert.equal(b.shown(), '/b');
  inStep(b);
  assert.deepEqual(b.entries(), ['/a', '/b', '/c']);
});

test('Back pressed while signing out opened the dialog: leave still signs out, stay does not', async () => {
  for (const leave of [true, false]) {
    const b = await browser(['/a', '/b', '/c'], 2);
    const d = dialog(b.router);
    const signOut = b.router.mayLeave('/login');
    await wait();
    b.back();
    b.deliver();
    await wait();
    assert.deepEqual(d.asked, ['/login']);
    await d.answer(leave);
    await b.flush();
    assert.equal(await signOut, leave, 'the action follows the answer, whatever Back did meanwhile');
    assert.equal(b.shown(), leave ? '/b' : '/c');
    inStep(b);
    assert.deepEqual(b.entries(), ['/a', '/b', '/c']);
  }
});

test('a guard that fails counts as stay and does not block the next Back', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  let calls = 0;
  b.router.guardNavigation(() => {
    calls++;
    return calls === 1 ? Promise.reject(new Error('boom')) : Promise.resolve(true);
  });
  b.back();
  b.deliver();
  await b.flush();
  assert.equal(b.shown(), '/c');
  inStep(b);
  b.back();
  await b.flush();
  assert.equal(b.shown(), '/b');
  inStep(b);
});

test('a leave answered with no guard in the way keeps working: Back moves the page', async () => {
  const b = await browser(['/a', '/b', '/c'], 2);
  b.back();
  await b.flush();
  assert.equal(b.shown(), '/b');
  inStep(b);
});

test('trailing slashes are stripped except on root', async () => {
  const b = await browser(['/'], 0);
  assert.equal(b.router.canonical('/'), '/');
  assert.equal(b.router.canonical('/devices/'), '/devices');
  assert.equal(b.router.canonical('/maintenance/?tab=1#top'), '/help?tab=1#top');
});

/**
 * A page with View Transitions, over the same fake history. `covers` are the games whose cover is drawn, as
 * { uuid: top }, and `draw(path)` gives the covers of the page a move shows. As in a browser, the update runs
 * a moment after the transition starts.
 */
async function morphs(at, covers, { draw = () => ({}), reduced = false } = {}) {
  const b = await browser([at], 0);
  globalThis.innerHeight = 900;
  globalThis.innerWidth = 1440;
  globalThis.CSS ??= { escape: (text) => text };
  globalThis.matchMedia = () => ({ matches: reduced });
  const element = (top) => ({ style: {}, getBoundingClientRect: () => ({ width: 200, top, bottom: top + 300, left: 0, right: 200 }) });
  const drawn = (list) => new Map(Object.entries(list).map(([uuid, top]) => [uuid, element(top)]));
  let page = drawn(covers);
  const parts = [{ marks: [], toggleAttribute(name, on) { if (on) this.marks.push(name); } }];
  const log = [];
  Object.assign(globalThis.document, {
    querySelectorAll: (selector) => {
      if (selector === 'main > *') return parts;
      const uuid = /^\[data-cover="(.+)"\]$/.exec(selector)?.[1];
      return page.has(uuid) ? [page.get(uuid)] : [];
    },
    startViewTransition(update) {
      const entry = { named: [...page.values()].filter((cover) => cover.style.viewTransitionName).length, skipped: false };
      log.push(entry);
      const done = wait().then(async () => {
        page = drawn(draw(location.pathname));
        await update();
        entry.after = [...page.values()].filter((cover) => cover.style.viewTransitionName).length;
      });
      return { ready: done, updateCallbackDone: done, finished: done.then(wait), skipTransition: () => { entry.skipped = true; } };
    },
  });
  return { ...b, log, parts, covers: () => [...page.values()] };
}

test('a move between two pages swaps at once and starts no transition, which would swallow the next clicks', async () => {
  const b = await morphs('/', { a: 100 });
  for (const path of ['/library', '/settings', '/devices', '/library/new', '/library/import', '/logs', '/']) {
    b.router.navigate(path);
    assert.equal(b.shown(), path, 'the page is there before the link’s handler returns');
  }
  // Neither does a game's page left for another page than Games, or opened from one: no cover awaits there.
  b.router.navigate('/library/a');
  b.router.navigate('/devices');
  assert.equal(b.shown(), '/devices');
  assert.deepEqual(b.log, []);
});

test('a cover in the window morphs into its game’s page and back, and its page does not fade as well', async () => {
  const b = await morphs('/library', { a: 100, z: 100 }, { draw: () => ({ a: 40 }) });
  for (const path of ['/library/a', '/library']) {
    b.router.navigate(path);
    await wait();
    await wait();
    assert.equal(b.shown(), path);
    assert.deepEqual(b.log.pop(), { named: 1, after: 1, skipped: false }, path);
    assert.deepEqual(b.parts[0].marks.splice(0), ['data-morphed']);
    await wait();
    assert.ok(b.covers().every((cover) => !cover.style.viewTransitionName), 'the name goes with the transition');
  }
});

test('a cover that is out of view, or motion that is reduced, means no transition at all', async () => {
  for (const [covers, options] of [[{ a: 2000 }, {}], [{ a: -400 }, {}], [{}, {}], [{ a: 100 }, { reduced: true }]]) {
    const b = await morphs('/library', covers, options);
    b.router.navigate('/library/a');
    assert.equal(b.shown(), '/library/a');
    assert.deepEqual(b.log, []);
  }
});

test('a cover the next page has no place for ends the transition at once, and the page fades in as any other', async () => {
  const b = await morphs('/library/a', { a: 40 }, { draw: () => ({ a: 5000 }) });
  b.router.navigate('/library');
  await wait();
  await wait();
  assert.equal(b.shown(), '/library');
  assert.deepEqual(b.log, [{ named: 1, after: 0, skipped: true }]);
  assert.deepEqual(b.parts[0].marks, []);
});

test('Home hands its cover to the stream page when the link names the game', async () => {
  const b = await morphs('/', { a: 100 }, { draw: () => ({ a: 40 }) });
  b.router.navigate('/stream', { cover: 'a' });
  await wait();
  await wait();
  assert.equal(b.shown(), '/stream');
  assert.deepEqual(b.log, [{ named: 1, after: 1, skipped: false }]);
});
