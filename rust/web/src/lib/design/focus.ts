/** Something in `row` the keyboard can stand on: its last button, as a row's actions are at its end. */
function target(row: Element): HTMLElement | null {
  if (row.matches('button:not(:disabled)')) return row as HTMLElement;
  const buttons = row.querySelectorAll<HTMLElement>('button:not(:disabled), a[href]');
  return buttons[buttons.length - 1] ?? row.querySelector<HTMLElement>('input:not(:disabled), select:not(:disabled)');
}

/**
 * `{@attach keepRowFocus}` on a list: when the row that held the focus is deleted, the focus moves to the row that
 * took its place, else the one before it, instead of back to the top of the page. After the last row it is the page's.
 */
export function keepRowFocus(list: HTMLElement): () => void {
  let held: Element | null = null;
  let place = -1;
  let waiting: ReturnType<typeof setTimeout> | undefined;
  const lost = () => !document.activeElement || document.activeElement === document.body;

  const remember = (event: FocusEvent) => {
    held = [...list.children].find((row) => row.contains(event.target as Node)) ?? null;
    place = held ? [...list.children].indexOf(held) : -1;
  };

  // The other rows' buttons can be off until the request behind the deletion is through.
  const move = (tries: number) => {
    if (!lost()) return;
    const rows = [...list.children];
    const next = [...rows.slice(place), ...rows.slice(0, place).reverse()].map(target).find(Boolean);
    if (next) next.focus();
    else if (tries) waiting = setTimeout(() => move(tries - 1), 50);
  };

  const observer = new MutationObserver((changes) => {
    if (!held || !changes.some((change) => [...change.removedNodes].includes(held as Element))) return;
    held = null;
    clearTimeout(waiting);
    move(20);
  });
  observer.observe(list, { childList: true });
  list.addEventListener('focusin', remember);
  return () => {
    observer.disconnect();
    clearTimeout(waiting);
    list.removeEventListener('focusin', remember);
    // The list went with its last row.
    if (held) setTimeout(() => { if (lost()) document.querySelector<HTMLElement>('main')?.focus({ preventScroll: true }); });
  };
}
