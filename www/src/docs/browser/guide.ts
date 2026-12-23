/** What scripts add to a guide: the contents follow the reader, code can be copied, wide tables take the keyboard,
 *  and the search opens. Without scripts the page is complete all the same. */

import { copy } from '../../lib/copy.ts'
import { closePanels, isOpen } from '../../lib/panel.ts'
import { wireSearch } from './open.ts'

/** Marks the section being read, beside the text and on the button that opens the contents. */
function followReader(page: HTMLElement): void {
  const list = page.querySelector<HTMLElement>('[data-contents]')
  if (!list) return
  const links = new Map([...list.querySelectorAll<HTMLAnchorElement>('a')].map((link) => [decodeURIComponent(link.hash.slice(1)), link]))
  const headings = [...links.keys()].map((id) => document.getElementById(id)).filter((heading) => heading !== null)
  const where = page.querySelector<HTMLElement>('[data-where] span')
  const untouched = where?.textContent ?? ''
  const box = list.closest<HTMLElement>('.contents')
  let now: HTMLAnchorElement | undefined

  function update() {
    const line = innerHeight * 0.28
    let current: HTMLElement | undefined
    for (const heading of headings) {
      if (heading.getBoundingClientRect().top > line) break
      current = heading
    }
    // The last sections of a page may be too short to reach the line.
    if (scrollY > 0 && scrollY + innerHeight >= document.documentElement.scrollHeight - 2) current = headings.at(-1)
    const link = current && links.get(current.id)
    if (link === now) return
    now?.removeAttribute('aria-current')
    for (const open of list?.querySelectorAll('.open') ?? []) open.classList.remove('open')
    now = link
    link?.setAttribute('aria-current', 'location')
    const section = link?.closest('[data-contents] > li')
    section?.classList.add('open')
    if (where) where.textContent = section?.querySelector('a')?.textContent ?? untouched
    if (link && box && box.scrollHeight > box.clientHeight) {
      const top = link.getBoundingClientRect().top - box.getBoundingClientRect().top
      if (top < 40 || top > box.clientHeight - 60) box.scrollTop += top - box.clientHeight / 3
    }
  }

  let waiting = false
  const soon = () => {
    if (waiting) return
    waiting = true
    requestAnimationFrame(() => {
      waiting = false
      update()
    })
  }
  addEventListener('scroll', soon, { passive: true })
  addEventListener('resize', soon, { passive: true })
  update()
}

/** Code and tables that are wider than the page scroll in themselves; then the arrow keys have to reach them. */
function reachWide(page: HTMLElement): void {
  const boxes = page.querySelectorAll<HTMLElement>('.guide-text pre, .guide-text .table')
  const watch = new ResizeObserver((changes) => {
    for (const { target } of changes) {
      const wide = target.scrollWidth > target.clientWidth + 1
      if (wide) target.setAttribute('tabindex', '0')
      else target.removeAttribute('tabindex')
      target.classList.toggle('wide', wide)
      if (target.classList.contains('table')) {
        if (wide) {
          target.setAttribute('role', 'group')
          target.setAttribute('aria-label', 'Table, scrolls sideways')
        } else {
          target.removeAttribute('role')
          target.removeAttribute('aria-label')
        }
      }
    }
  })
  for (const box of boxes) watch.observe(box)
}

function copyCode(page: HTMLElement): void {
  page.addEventListener('click', (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>('.code > .take')
    const code = button?.parentElement?.querySelector('code')
    if (button && code) void copy(button, code)
  })
}

export function wireGuide(): void {
  wireSearch()
  const page = document.querySelector<HTMLElement>('[data-guide]')
  if (!page) return
  followReader(page)
  reachWide(page)
  copyCode(page)

  // The page being read is in view in the list, also when that list is long and its end below the window.
  const shelf = page.querySelector<HTMLElement>('.shelf')
  const current = shelf?.querySelector<HTMLElement>('.guides a[aria-current]')
  const show = () => {
    const list = shelf && isOpen(shelf) ? shelf : shelf?.querySelector<HTMLElement>('.guides')
    if (!list || !current) return
    const box = list.getBoundingClientRect()
    const room = Math.min(box.bottom, innerHeight) - box.top
    const top = current.getBoundingClientRect().top - box.top + list.scrollTop
    if (top > room - 80) list.scrollTop = top - room / 2
  }
  show()
  shelf?.addEventListener('toggle', () => {
    if (isOpen(shelf)) show()
  })

  // A panel left open while the window grows would lie over the list it turns into.
  for (const width of ['(min-width: 960px)', '(min-width: 1240px)']) matchMedia(width).addEventListener('change', closePanels)
}
