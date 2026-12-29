import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

// The ring around a live dot stands still while nobody can see it (lib/design/live.ts).

const server = await createTestServer();
const { liveMark } = await server.ssrLoadModule('/src/lib/design/live.ts');
const source = (path) => readFileSync(new URL(`./src/${path}`, import.meta.url), 'utf8');

const mark = () => {
  const attributes = new Set();
  return {
    toggleAttribute: (name, on) => (on ? attributes.add(name) : attributes.delete(name)),
    removeAttribute: (name) => attributes.delete(name),
    get still() {
      return attributes.has('data-still');
    },
  };
};

function browser(t) {
  const observers = [];
  globalThis.document = Object.assign(new EventTarget(), { hidden: false });
  globalThis.IntersectionObserver = class {
    seen = new Set();
    constructor(report) {
      this.report = (target, isIntersecting) => report([{ target, isIntersecting }]);
      observers.push(this);
    }
    observe(node) { this.seen.add(node); }
    unobserve(node) { this.seen.delete(node); }
    disconnect() { this.closed = true; }
  };
  t.after(() => {
    delete globalThis.document;
    delete globalThis.IntersectionObserver;
  });
  return {
    observers,
    hide(hidden) {
      document.hidden = hidden;
      document.dispatchEvent(new Event('visibilitychange'));
    },
  };
}

test('the ring moves in the window, and stands still out of it and in a hidden tab', (t) => {
  const b = browser(t);
  const near = mark();
  const far = mark();
  const actions = [liveMark(near), liveMark(far)];
  assert.equal(b.observers.length, 1, 'all marks share one observer');
  const [observer] = b.observers;
  observer.report(near, true);
  observer.report(far, false);
  assert.deepEqual([near.still, far.still], [false, true]);
  b.hide(true);
  assert.deepEqual([near.still, far.still], [true, true]);
  // Back in the tab only the one in the window moves again.
  b.hide(false);
  assert.deepEqual([near.still, far.still], [false, true]);
  observer.report(far, true);
  assert.equal(far.still, false);
  for (const action of actions) action.destroy();
  assert.equal(observer.closed, true, 'the last mark takes the observer with it');
  b.hide(true);
  assert.equal(near.still, false);
});

test('only a mark that is live is watched, and it follows the state', (t) => {
  const b = browser(t);
  const node = mark();
  const action = liveMark(node, false);
  assert.equal(b.observers.length, 0);
  action.update(true);
  action.update(true);
  assert.equal(b.observers[0].seen.size, 1);
  b.observers[0].report(node, false);
  action.update(false);
  assert.equal(node.still, false);
  assert.equal(b.observers[0].closed, true);
  action.destroy();
});

test('a browser without the observer keeps the ring moving', () => {
  const node = mark();
  const action = liveMark(node);
  assert.equal(node.still, false);
  action.destroy();
});

test('every live mark is watched, and a still one pauses its ring', () => {
  for (const path of ['components/StatusPill.svelte', 'components/Badge.svelte', 'components/shell/LiveBadge.svelte']) {
    for (const tag of source(path).match(/<span[^>]*live-mark[^>]*>/g)) assert.match(tag, /use:liveMark/, path);
  }
  assert.match(source('styles/base.css'), /\.live-mark\[data-still\]::after \{\s*animation-play-state: paused;/);
});
