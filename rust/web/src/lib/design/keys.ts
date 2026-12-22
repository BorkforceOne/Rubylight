// Keyboard models shared by composite widgets (tabs, segmented controls, grids).

/** Orientation of a one-dimensional composite widget. */
export type Orientation = 'horizontal' | 'vertical';

/**
 * The index a roving-tabindex widget moves to for a key press, or null when the
 * key is not one it handles. Arrows wrap; Home and End jump to the ends;
 * disabled items are skipped.
 */
export function rovingIndex(
  current: number,
  key: string,
  count: number,
  orientation: Orientation = 'horizontal',
  disabled: (index: number) => boolean = () => false,
): number | null {
  if (count <= 0) return null;
  const [back, forward] = orientation === 'horizontal' ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown'];
  let step: number;
  let from: number;
  if (key === forward) [step, from] = [1, current];
  else if (key === back) [step, from] = [-1, current];
  else if (key === 'Home') [step, from] = [1, -1];
  else if (key === 'End') [step, from] = [-1, count];
  else return null;
  for (let i = 1; i <= count; i++) {
    const next = (((from + step * i) % count) + count) % count;
    if (!disabled(next)) return next;
  }
  return null;
}

const FIELD = 'input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled)';

/**
 * For a row of buttons that goes away with what it did (Save, Reset): the focus it held returns to
 * the form it belongs to, instead of falling to the page. `within` names another ancestor to look in,
 * and `find` what to focus there before its first field.
 */
export function returnFocus(node: HTMLElement, { within = 'form', find = FIELD }: { within?: string; find?: string } = {}): { destroy(): void } {
  const home = node.closest(within) ?? node.parentElement;
  let held = node.contains(document.activeElement);
  const enter = () => (held = true);
  const leave = () => (held = false);
  node.addEventListener('focusin', enter);
  node.addEventListener('focusout', leave);
  return {
    destroy() {
      node.removeEventListener('focusin', enter);
      node.removeEventListener('focusout', leave);
      if (!held) return;
      requestAnimationFrame(() => {
        if (document.activeElement && document.activeElement !== document.body) return;
        (home?.querySelector<HTMLElement>(find) ?? home?.querySelector<HTMLElement>(FIELD))?.focus({ preventScroll: within !== 'form' });
      });
    },
  };
}
