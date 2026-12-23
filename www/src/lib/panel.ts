/** The panels that open over a page: the menu, and beside a guide its two lists. They are popovers, so the browser opens
 *  and closes them. An iPhone that ends at iOS 16 doesn't know popovers yet: there this file does it, and the class
 *  `open` says what :popover-open says elsewhere. */

const native = 'popover' in HTMLElement.prototype
const opened = native ? ':popover-open' : '.open'

export const isOpen = (panel: HTMLElement) => panel.matches(opened)

export function closePanels() {
  for (const panel of document.querySelectorAll<HTMLElement>(`[popover]${opened}`)) {
    if (native) panel.hidePopover()
    else turn(panel, false)
  }
}

export function wirePanels() {
  document.addEventListener('click', ({ target }) => {
    if ((target as HTMLElement).closest('[popover] a')) closePanels()
  })
  // until iOS 18.3 an iPhone leaves a popover open when somebody taps beside it
  document.addEventListener('pointerup', ({ target }) => {
    if (!(target as HTMLElement).closest('[popover], [popovertarget]')) closePanels()
  })
  if (!native) standIn()
}

function turn(panel: HTMLElement, open: boolean) {
  panel.classList.toggle('open', open)
  document.querySelector(`[popovertarget='${panel.id}']:not([popovertargetaction])`)?.setAttribute('aria-expanded', String(open))
  panel.dispatchEvent(new Event('toggle'))
}

function standIn() {
  for (const panel of document.querySelectorAll<HTMLElement>('[popover]')) {
    panel.tabIndex = -1
    turn(panel, false)
  }
  let from: HTMLElement | null = null
  document.addEventListener('click', ({ target, detail }) => {
    const button = (target as HTMLElement).closest<HTMLElement>('[popovertarget]')
    const panel = document.getElementById(button?.getAttribute('popovertarget') ?? '')
    if (!panel) return
    const open = !isOpen(panel)
    closePanels()
    if (open) {
      from = button
      turn(panel, true)
      panel.focus({ preventScroll: true })
    } else if (!detail) from?.focus() // by keyboard: a mouse and a finger leave the focus alone
  })
  document.addEventListener('keydown', ({ key }) => {
    if (key !== 'Escape' || !document.querySelector('[popover].open')) return
    closePanels()
    from?.focus()
  })
}
