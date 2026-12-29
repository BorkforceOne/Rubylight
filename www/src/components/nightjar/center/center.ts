/** The Control Center on /nightjar/: it rises over the game as soon as somebody looks, leaves and comes back with the drawn
 *  keys, and does what is pressed on it. What the strip for the picture sets is seen in the game at once. The game behind it
 *  is the one from /play/, driving itself; it is fetched when the section comes near and draws only while somebody can see it. */

import type { Lang } from '@/i18n/routes.ts'
import type { Table } from '@/scripts/play/table.ts'
import { rate, rates } from './rates.ts'

const calm = matchMedia('(prefers-reduced-motion: reduce)')
/** How long one sees the game alone before the menu comes. */
const alone = 900
/** How long the app's answer stands over the game. */
const answer = 3200

for (const root of document.querySelectorAll<HTMLElement>('[data-center]')) center(root)

function center(root: HTMLElement) {
  const one = <T extends HTMLElement>(name: string) => root.querySelector<T>(`[data-${name}]`) as T
  const all = <T extends HTMLElement>(name: string) => [...root.querySelectorAll<T>(`[data-${name}]`)]
  const quiet = { preventScroll: true }
  const lang = document.documentElement.lang as Lang
  const menu = one('menu')
  const words: { auto: string; muted: string; percent: string } = JSON.parse(menu.dataset['words'] ?? '{}')
  const screen = menu.parentElement as HTMLElement
  const [floor, row, strip, more] = [one('floor'), one('row'), one('strip'), one('more')]
  const resume = row.querySelector('[data-return]') as HTMLElement
  const pages = all('page')
  const names = all('area')
  const combos = all<HTMLButtonElement>('combo')
  const tile = (name: string) => one<HTMLButtonElement>(`tile="${name}"`)

  /** Gives the focus to the first of these that can be seen and used. Escape is heard as long as something in the menu has it. */
  const focus = (...ones: (HTMLElement | undefined)[]) => ones.find((one) => one?.offsetWidth && !one.matches(':disabled'))?.focus(quiet)

  // ---- what stands on the screen: the row, the strip for the picture in its place, or the panel with everything else

  let place = 'row'

  function show(next: string) {
    place = next
    const beside = next !== 'row' && next !== 'picture-strip'
    letters(false)
    floor.hidden = beside
    more.hidden = !beside
    row.hidden = next !== 'row'
    strip.hidden = next !== 'picture-strip'
    for (const page of pages) {
      page.hidden = page.dataset['page'] !== next
      if (!page.hidden) one('title').textContent = page.dataset['name'] ?? ''
    }
    for (const name of names) {
      const here = name.dataset['area'] === next
      name.classList.toggle('now', here)
      name.querySelector('button')?.setAttribute('aria-expanded', String(here))
    }
    one('pages').scrollTop = 0
  }

  function open(on: boolean) {
    menu.classList.toggle('open', on)
    menu.inert = !on
    show('row')
    for (const combo of combos) {
      combo.classList.toggle('down', on && combo.classList.contains('down'))
      combo.setAttribute('aria-expanded', String(on))
    }
  }

  function close() {
    open(false)
    combos.find((combo) => combo.offsetWidth)?.focus(quiet)
  }

  /** One step back, as Escape and B in the app: from a page to More, from there to the row, from the row to the game. */
  function back() {
    if (place === 'row') return letters() ? letters(false) : close()
    const [from, up] = [place, place === 'more' || place === 'picture-strip' ? 'row' : 'more']
    show(up)
    const button = up === 'more' ? one(`open="${from}"`) : tile(from === 'more' ? 'more' : 'picture')
    button.focus(quiet)
  }

  /** The keyboard for the PC, over the row. */
  function letters(on?: boolean): boolean {
    const board = one('letters')
    if (on !== undefined) {
      board.hidden = !on
      tile('pc_keyboard').setAttribute('aria-pressed', String(on))
    }
    return !board.hidden
  }

  let told = 0
  function tell(text: string) {
    const notice = one('notice')
    notice.textContent = text
    notice.classList.add('up')
    clearTimeout(told)
    told = window.setTimeout(() => notice.classList.remove('up'), answer)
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
    combo.addEventListener('click', () => {
      const on = !menu.classList.contains('open')
      mine()
      for (const other of combos) other.classList.toggle('down', on && other === combo)
      open(on)
      if (on) resume.focus(quiet)
    })
  }
  // a window that gets narrower takes tiles out of the row, and maybe the one with the focus
  new ResizeObserver(() => {
    const held = document.activeElement as HTMLElement
    if (row.contains(held)) focus(held, resume)
  }).observe(screen)
  for (const button of all('return')) button.addEventListener('click', close)
  // as in the app, a press on the game beside the menu goes back to it too
  one('game').addEventListener('click', () => {
    if (menu.classList.contains('open')) close()
  })
  one('back').addEventListener('click', back)
  menu.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') back()
    else if (event.key === 'z' && (event.ctrlKey || event.metaKey) && place === 'picture-strip') undo()
    else return
    event.preventDefault()
  })

  tile('pc_keyboard').addEventListener('click', () => letters(!letters()))
  for (const button of all('letters-key')) {
    button.addEventListener('click', () => {
      show('row')
      letters(true)
      focus(tile('pc_keyboard'), resume)
    })
  }
  for (const button of all('tells')) button.addEventListener('click', () => tell(button.dataset['tells'] ?? ''))
  tile('more').addEventListener('click', () => {
    show('more')
    all('open')[0]?.focus(quiet)
  })
  for (const button of all('open')) {
    button.addEventListener('click', () => {
      show(button.dataset['open'] ?? 'more')
      one('back').focus(quiet)
    })
  }
  for (const name of names) {
    const there = () => {
      mine()
      open(true)
      show(name.dataset['area'] ?? 'more')
    }
    name.addEventListener('pointerenter', ({ pointerType }) => {
      if (pointerType === 'mouse' && !menu.contains(document.activeElement)) there()
    })
    name.addEventListener('click', () => {
      there()
      one('back').focus(quiet)
    })
  }

  // ---- switches: the same one may stand in the row and on a page

  for (const button of all('switch')) {
    if (button.dataset['switch'] === 'stream_volume') continue
    button.addEventListener('click', () => {
      const on = button.getAttribute('aria-pressed') !== 'true'
      for (const same of all(`switch="${button.dataset['switch']}"`)) turn(same, on)
      if (button.dataset['switch'] === 'overlay') one('meter').hidden = !on
    })
  }

  function turn(button: HTMLElement, on: boolean) {
    button.setAttribute('aria-pressed', String(on))
    const state = button.querySelector<HTMLElement>('[data-state]')
    if (state) state.textContent = (on ? state.dataset['on'] : state.dataset['off']) ?? ''
  }

  // ---- the sound

  const volume = one<HTMLInputElement>('volume')
  let muted = false
  function sound() {
    const loud = volume.value + words.percent
    for (const place of all('shows="sound"')) place.textContent = muted ? words.muted : loud
    one('shows="volume"').textContent = loud
    volume.setAttribute('aria-valuetext', loud)
    volume.style.setProperty('--at', String(volume.valueAsNumber / 100))
    tile('mute_audio').classList.toggle('muted', muted)
    turn(one('switch="stream_volume"'), muted)
  }
  volume.addEventListener('input', sound)
  for (const button of [tile('mute_audio'), one('switch="stream_volume"')]) {
    button.addEventListener('click', () => {
      muted = !muted
      sound()
    })
  }
  sound()

  // ---- the picture: each setting works at once, and Undo takes back what has changed since the strip came up

  const sliders = all<HTMLInputElement>('rate')
  const knob = sliders.find((slider) => strip.contains(slider))
  const values = all<HTMLInputElement>('value')
  const settings = all<HTMLButtonElement>('setting')
  const [auto, less, greater, reset, done] = [one('auto'), one('step="-1"'), one('step="1"'), one('undo'), one('done')] as HTMLButtonElement[]
  const chosen = () => Object.fromEntries(values.filter(({ checked }) => checked).map(({ name, value }) => [name, value]))
  const now = { at: sliders[0]?.valueAsNumber ?? 0, auto: false, chosen: chosen() }
  let before = structuredClone(now)

  /** While Nightjar chooses the bitrate, that it moves is nobody's change. */
  const changed = () => now.auto !== before.auto || (!now.auto && now.at !== before.at) || Object.entries(now.chosen).some(([name, value]) => before.chosen[name] !== value)

  function paint() {
    const held = document.activeElement
    const mbps = rate(now.at, lang)
    for (const slider of sliders) {
      slider.valueAsNumber = now.at
      slider.disabled = now.auto
      slider.setAttribute('aria-valuetext', mbps)
      slider.style.setProperty('--at', String(now.at / (rates.length - 1)))
    }
    for (const place of all('shows="rate"')) place.textContent = mbps
    for (const place of all('shows="bitrate"')) place.textContent = now.auto ? words.auto : mbps
    for (const input of values) input.checked = now.chosen[input.name] === input.value
    screen.dataset['scaling'] = now.chosen['cc-scaling']
    auto?.setAttribute('aria-pressed', String(now.auto))
    if (less) less.disabled = now.auto || now.at === 0
    if (greater) greater.disabled = now.auto || now.at === rates.length - 1
    if (!reset || !done) return
    reset.disabled = !changed()
    // what had the focus can't be used now: − or + at its end, the slider under Auto, or Undo
    if (held?.matches(':disabled')) focus(held === reset ? done : knob, auto, done)
  }

  function undo() {
    Object.assign(now, structuredClone(before))
    paint()
  }

  function choose(id: string | undefined) {
    for (const setting of settings) {
      const here = setting.dataset['setting'] === id
      setting.setAttribute('aria-selected', String(here))
      setting.tabIndex = here ? 0 : -1
    }
    for (const part of all('values')) part.hidden = part.dataset['values'] !== id
  }

  tile('picture').addEventListener('click', () => {
    before = structuredClone(now)
    choose(settings[0]?.dataset['setting'])
    paint()
    show('picture-strip')
    focus(knob, auto)
  })
  settings.forEach((setting, i) => {
    setting.addEventListener('click', () => {
      // where only one name has room, a press on it goes on to the next
      const single = settings.filter(({ offsetWidth }) => offsetWidth).length === 1
      const next = single ? settings[(i + 1) % settings.length] : setting
      choose(next?.dataset['setting'])
      next?.focus(quiet)
    })
  })
  one('names').addEventListener('keydown', (event) => {
    const at = settings.findIndex((setting) => setting === document.activeElement)
    const next = { ArrowRight: at + 1, ArrowDown: at + 1, ArrowLeft: at - 1, ArrowUp: at - 1, Home: 0, End: settings.length - 1 }[event.key]
    if (at < 0 || next === undefined) return
    event.preventDefault()
    const setting = settings[(next + settings.length) % settings.length]
    choose(setting?.dataset['setting'])
    setting?.focus(quiet)
  })
  for (const slider of sliders) {
    slider.addEventListener('input', () => {
      now.at = slider.valueAsNumber
      paint()
    })
  }
  for (const button of [less, greater]) {
    button?.addEventListener('click', () => {
      now.at = Math.min(Math.max(now.at + Number(button.dataset['step']), 0), rates.length - 1)
      paint()
    })
  }
  auto?.addEventListener('click', () => {
    now.auto = !now.auto
    paint()
  })
  for (const input of values) {
    input.addEventListener('change', () => {
      now.chosen = chosen()
      paint()
    })
  }
  reset?.addEventListener('click', undo)
  done?.addEventListener('click', back)
  paint()

  // ---- the game

  const hold = one<HTMLButtonElement>('hold')
  const canvas = one<HTMLCanvasElement>('canvas')
  let table: Table | null = null
  const pause = all('pause')
  const rest = (on: boolean) => {
    if (table) table.rest = on || calm.matches
    for (const button of pause) button.classList.toggle('paused', on)
    hold.classList.toggle('on', on)
    hold.setAttribute('aria-label', (on ? hold.dataset['go'] : hold.dataset['stop']) ?? '')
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
