/**
 * Work that can wait: one task at a time, each in a moment the browser has nothing better to do.
 * The first that fails ends the row, because the next would most likely fail the same way.
 */

/** Safari has no idle callback; a short wait lets the page draw first. */
const FALLBACK_MS = 200;
/** A page that never rests (a game streams, a log runs) still gets its turn. */
const LATEST_MS = 3000;

function idle(task: () => void): () => void {
  if (typeof requestIdleCallback === 'function') {
    const id = requestIdleCallback(task, { timeout: LATEST_MS });
    return () => cancelIdleCallback(id);
  }
  const id = setTimeout(task, FALLBACK_MS);
  return () => clearTimeout(id);
}

/** Whether the browser was told to save data: then nothing loads before somebody asks for it. */
export function savesData(): boolean {
  const { connection } = navigator as Navigator & { connection?: { saveData?: boolean } };
  return connection?.saveData === true || matchMedia('(prefers-reduced-data: reduce)').matches;
}

/** Runs `tasks` in order while the browser is idle; the returned function stops before the next one. */
export function whenIdle(tasks: readonly (() => Promise<unknown>)[]): () => void {
  let stopped = false;
  let cancel = () => {};
  const next = (at: number) => {
    const task = tasks[at];
    if (stopped || !task) return;
    cancel = idle(() => void task().then(() => next(at + 1), () => {}));
  };
  next(0);
  return () => {
    stopped = true;
    cancel();
  };
}
