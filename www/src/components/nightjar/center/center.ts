/** The Control Center on /nightjar/: it slides in over the game as soon as somebody looks, leaves and comes back with the
 *  drawn keys, and shows the page of whatever area one points at. The game behind it is the one from /play/, driving
 *  itself; it is fetched when the section comes near and draws only while somebody can see it. */

import type { Table } from '@/scripts/play/table.ts'

const calm = matchMedia('(prefers-reduced-motion: reduce)')
/** How long one sees the game alone before the menu comes. */
const alone = 900

for (const root of document.querySelectorAll<HTMLElement>('[data-center]')) center(root)

function center(root: HTMLElement) {
  const one = <T extends HTMLElement>(name: string) => root.querySelector<T>(`[data-${name}]`) as T
  const all = <T extends HTMLElement>(name: string) => [...root.querySelectorAll<T>(`[data-${name}]`)]
  const menu = one('menu')
  const screen = menu.parentElement as HTMLElement
  const tabs = all<HTMLButtonElement>('tab')
  const pages = all('page')
  const names = all('area')
  const combos = all<HTMLButtonElement>('combo')

  const rail = one('tabs')
  const up = one<HTMLButtonElement>('back')
  const more = one<HTMLButtonElement>('action="more"')
  const quality = one<HTMLButtonElement>('action="rate_change"')
  const keyboard = all<HTMLButtonElement>('action="keyboard"')
  let last = 'quick'
  let origin = more

  function keys(on: boolean) {
    for (const button of keyboard) button.setAttribute('aria-pressed', String(on))
    for (const board of all('keys')) board.hidden = !on
  }

  // Remember the last area under More. Every new opening starts on the short page.
  function show(id?: string) {
    keys(false)
    if (id) last = id
    rail.hidden = up.hidden = one('caps').hidden = !id
    for (const tab of tabs) {
      const here = tab.dataset['tab'] === last
      tab.setAttribute('aria-selected', String(here))
      tab.tabIndex = here ? 0 : -1
    }
    for (const page of pages) page.hidden = page.dataset['page'] !== (id ?? 'main')
    for (const name of names) {
      const selected = !!id && name.dataset['area'] === id
      name.classList.toggle('now', selected)
      name.querySelector('button')?.setAttribute('aria-expanded', String(selected))
    }
    one('pages').scrollTop = 0
  }

  function open(on: boolean) {
    menu.classList.toggle('open', on)
    menu.inert = !on
    if (!on) show()
    for (const combo of combos) {
      combo.classList.toggle('down', on && combo.classList.contains('down'))
      combo.setAttribute('aria-expanded', String(on))
    }
  }

  function close() {
    open(false)
    combos.find((combo) => combo.offsetWidth)?.focus({ preventScroll: true })
  }

  function back() {
    if (rail.hidden) return close()
    show()
    origin.focus()
  }

  /** Whatever somebody does here themselves is more than the greeting. */
  let greeting = 0
  const mine = () => {
    clearTimeout(greeting)
    greeting = -1
  }

  open(false)
  new IntersectionObserver(
    (entries, eye) => {
      // who comes from below meets the menu's place first, and shall find the menu there
      const below = entries.some((entry) => entry.isIntersecting && entry.boundingClientRect.top < 0)
      if (!below && !entries.some((entry) => entry.intersectionRatio >= 0.55)) return
      eye.disconnect()
      if (!greeting) greeting = window.setTimeout(() => open(true), calm.matches || below ? 0 : alone)
    },
    { threshold: [0, 0.2, 0.4, 0.55] },
  ).observe(screen)

  for (const combo of combos) {
    combo.addEventListener('click', (event) => {
      const on = !menu.classList.contains('open')
      mine()
      for (const other of combos) other.classList.toggle('down', on && other === combo)
      open(on)
      if (on && !event.detail) keyboard[0]?.focus()
    })
  }
  one('return').addEventListener('click', close)
  up.addEventListener('click', back)
  menu.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return
    event.preventDefault()
    if (keyboard[0]?.getAttribute('aria-pressed') === 'true') keys(false)
    else back()
  })
  for (const button of keyboard) button.addEventListener('click', () => keys(button.getAttribute('aria-pressed') !== 'true'))
  more.addEventListener('click', () => {
    origin = more
    show(last)
    tabs.find((tab) => tab.tabIndex === 0)?.focus()
  })
  quality.addEventListener('click', () => {
    origin = quality
    show('picture')
    one('slider="rate_change"').focus()
  })
  for (const slider of all<HTMLInputElement>('slider')) {
    slider.addEventListener('input', () => {
      const value = slider.value + (slider.dataset['unit'] ?? '')
      slider.setAttribute('aria-valuetext', value)
      const label = slider.previousElementSibling
      if (label) label.textContent = value
    })
  }

  for (const tab of tabs) tab.addEventListener('click', () => show(tab.dataset['tab']))
  rail.addEventListener('keydown', (event) => {
    const at = tabs.findIndex((tab) => tab === document.activeElement)
    const next = { ArrowRight: at + 1, ArrowDown: Math.min(at + 4, tabs.length - 1), ArrowLeft: at - 1, ArrowUp: Math.max(at - 4, 0), Home: 0, End: tabs.length - 1 }[event.key]
    if (at < 0 || next === undefined) return
    event.preventDefault()
    const tab = tabs[(next + tabs.length) % tabs.length]
    tab?.focus()
    show(tab?.dataset['tab'])
  })

  for (const name of names) {
    const there = () => {
      mine()
      origin = more
      open(true)
      show(name.dataset['area'])
    }
    name.addEventListener('pointerenter', ({ pointerType }) => {
      if (pointerType === 'mouse' && !menu.contains(document.activeElement)) there()
    })
    name.addEventListener('click', () => {
      there()
      tabs.find((tab) => tab.tabIndex === 0)?.focus()
    })
  }

  for (const button of all<HTMLButtonElement>('switch')) {
    button.addEventListener('click', () => {
      const on = button.getAttribute('aria-pressed') !== 'true'
      button.setAttribute('aria-pressed', String(on))
      const state = button.querySelector<HTMLElement>('[data-state]')
      if (state) state.textContent = (on ? state.dataset['on'] : state.dataset['off']) ?? ''
    })
  }

  // ---- the game

  const hold = one<HTMLButtonElement>('hold')
  const canvas = one<HTMLCanvasElement>('canvas')
  let table: Table | null = null
  const pause = all<HTMLButtonElement>('action="suspend_game"')
  const rest = (on: boolean) => {
    if (table) table.rest = on || calm.matches
    for (const button of pause) button.classList.toggle('paused', on)
    hold.classList.toggle('on', on)
    hold.setAttribute('aria-label', (on ? hold.dataset['go'] : hold.dataset['pause']) ?? '')
  }
  for (const button of [...pause, hold]) button.addEventListener('click', () => rest(!hold.classList.contains('on')))
  calm.addEventListener('change', () => rest(calm.matches))

  /** The still picture stays where the game can't run, and where somebody saves data or doesn't want things to move. */
  async function start() {
    const saves = (navigator as { connection?: { saveData?: boolean } }).connection?.saveData
    if (calm.matches || saves) return
    try {
      const { Table } = await import('@/scripts/play/table.ts')
      table = await Table.open(canvas, '/world/car.bin')
    } catch (why) {
      console.warn(why)
    }
    if (!table) return
    rest(hold.classList.contains('on'))
    screen.classList.add('live')
    hold.hidden = false
  }
  canvas.addEventListener('webglcontextlost', () => {
    screen.classList.remove('live')
    hold.hidden = true
  })
  new IntersectionObserver(
    (entries, eye) => {
      if (!entries.some((entry) => entry.isIntersecting)) return
      eye.disconnect()
      void start()
    },
    { rootMargin: '700px' },
  ).observe(screen)
}
