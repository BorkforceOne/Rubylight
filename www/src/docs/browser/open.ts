/** Opens the search: with its buttons, with "/" and with Ctrl+K. Everything else of it is loaded at that moment. */

import { closePanels } from '../../lib/panel.ts'

const editable = (target: EventTarget | null) => target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))

/** The site may have changed since this page was opened, and then its old scripts are gone. */
function lost(box: HTMLDialogElement): void {
  for (const line of box.querySelectorAll('[data-found] .hint, [data-search-status]')) line.textContent = 'The search couldn’t load. Reload this page and try again.'
}

export function wireSearch(): void {
  const box = document.querySelector<HTMLDialogElement>('[data-search-box]')
  if (!box || box.dataset['wired']) return
  box.dataset['wired'] = 'yes'
  const input = box.querySelector('input')

  function open() {
    if (!box || box.open) return
    closePanels()
    box.showModal()
    input?.focus()
    input?.select()
    import('./search.ts').then(
      ({ start }) => start(box),
      () => lost(box),
    )
  }

  document.addEventListener('click', (event) => {
    if ((event.target as HTMLElement).closest('[data-search]')) open()
  })
  // A click beside the box closes it; closedby="any" does the same where a browser knows it. The box itself listens,
  // because on an iPhone clicks on anything but buttons and links may never reach the document.
  box.addEventListener('click', (event) => {
    if (event.target === box || (event.target as HTMLElement).closest('[data-search-close]')) box.close()
  })
  document.addEventListener('keydown', (event) => {
    const slash = event.key === '/' && !event.ctrlKey && !event.metaKey && !event.altKey && !editable(event.target)
    const letter = event.key.toLowerCase() === 'k' && (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey
    if (!slash && !letter) return
    event.preventDefault()
    open()
  })
}
