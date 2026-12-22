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
        if (target) return target()?.focus();
        home?.querySelector<HTMLElement>('input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled)')?.focus();
      });
    },
  };
}
