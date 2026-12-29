// Where the keyboard goes on when the control it was on leaves the page.

/**
 * For a row of buttons that goes away with what it did (Save, Reset): the focus it held returns to
 * the form it belongs to, or to `target`, instead of falling to the page.
 */
export function returnFocus(node: HTMLElement, target?: () => HTMLElement | null | undefined): { destroy(): void } {
  const home = node.closest('form') ?? node.parentElement;
  let held = node.contains(document.activeElement);
  const enter = () => (held = true);
  // Only a move to another control lets go: a button that is disabled or removed under the focus also
  // reports it leaving, to nowhere.
  const leave = (event: FocusEvent) => (held = !event.relatedTarget);
  node.addEventListener('focusin', enter);
  node.addEventListener('focusout', leave);
  return {
    destroy() {
      node.removeEventListener('focusin', enter);
      node.removeEventListener('focusout', leave);
      if (!held) return;
      requestAnimationFrame(() => {
        if (document.activeElement && document.activeElement !== document.body) return;
        if (target) {
          target()?.focus();
          // A callback can move focus itself. Undo can also remove its entire row.
          if (!document.activeElement || document.activeElement === document.body)
            document.querySelector<HTMLElement>('main')?.focus({ preventScroll: true });
          return;
        }
        home?.querySelector<HTMLElement>('input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled)')?.focus();
      });
    },
  };
}

/** Something in `row` the keyboard can stand on: its last button, as a row's actions are at its end. */
function footing(row: Element): HTMLElement | null {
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
    const next = [...rows.slice(place), ...rows.slice(0, place).reverse()].map(footing).find(Boolean);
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
