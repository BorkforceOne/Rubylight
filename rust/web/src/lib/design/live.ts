/**
 * The ring of `.live-mark` (styles/base.css) moves only while somebody can see it. An endless animation
 * keeps the browser drawing at the screen's full rate, also for a mark that is scrolled away, so one
 * observer shared by every mark holds the ring still (`data-still`) out of the window and in a hidden tab.
 */

/** The marks on the page, and whether each is in the window. */
const marks = new Map<Element, boolean>();
let observer: IntersectionObserver | null = null;

const show = (mark: Element, inView: boolean) => mark.toggleAttribute('data-still', !inView || document.hidden);

function visibility() {
  for (const [mark, inView] of marks) show(mark, inView);
}

function watch(mark: Element) {
  if (!observer) {
    observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!marks.has(entry.target)) continue;
        marks.set(entry.target, entry.isIntersecting);
        show(entry.target, entry.isIntersecting);
      }
      // The ring leaves its dot by half its size, and should already move when it scrolls in.
    }, { rootMargin: '32px' });
    document.addEventListener('visibilitychange', visibility);
  }
  marks.set(mark, true);
  show(mark, true);
  observer.observe(mark);
}

function unwatch(mark: Element) {
  if (!marks.delete(mark)) return;
  mark.removeAttribute('data-still');
  observer?.unobserve(mark);
  if (marks.size) return;
  observer?.disconnect();
  observer = null;
  document.removeEventListener('visibilitychange', visibility);
}

/** Use on the element that wears `.live-mark`; `live` says whether it does now. */
export function liveMark(node: Element, live = true) {
  // An old TV's browser may have no observer: the ring then moves all the time, as it always did.
  const set = (on: boolean) => {
    if (typeof IntersectionObserver === 'undefined' || on === marks.has(node)) return;
    if (on) watch(node);
    else unwatch(node);
  };
  set(live);
  return { update: set, destroy: () => set(false) };
}
