/** Night and day: the switch in the header, the browser's own bar, and everyone who wants to know. */

type Theme = 'dark' | 'light'

const root = document.documentElement
const system = matchMedia('(prefers-color-scheme: dark)')

/** What is on screen now. */
export function theme(): Theme {
  const set = root.dataset['theme']
  return set === 'light' || set === 'dark' ? set : system.matches ? 'dark' : 'light'
}

function tell() {
  const bar = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
  if (bar) bar.content = getComputedStyle(root).getPropertyValue('--bg').trim()
  for (const button of document.querySelectorAll<HTMLButtonElement>('[data-theme-switch]')) button.setAttribute('aria-checked', String(theme() === 'light'))
  document.dispatchEvent(new Event('themechange'))
}

function choose(next: Theme) {
  root.dataset['theme'] = next
  try {
    localStorage.setItem('theme', next)
  } catch {
    // a browser that keeps nothing still switches this page
  }
  tell()
}

/** Takes over what was chosen on another page. */
function again() {
  try {
    const kept = localStorage.getItem('theme')
    if ((kept === 'light' || kept === 'dark') && kept !== theme()) choose(kept)
  } catch {
    // nothing was kept
  }
}

export function onTheme(call: () => void) {
  document.addEventListener('themechange', call)
}

export function wireThemeSwitch() {
  for (const button of document.querySelectorAll<HTMLButtonElement>('[data-theme-switch]')) {
    button.addEventListener('click', () => choose(theme() === 'dark' ? 'light' : 'dark'))
  }
  system.addEventListener('change', tell)
  // the Back button brings a page as it was left, and a second tab may be open
  addEventListener('pageshow', (event) => {
    if (event.persisted) again()
  })
  addEventListener('storage', (event) => {
    if (event.key === 'theme') again()
  })
  tell()
}
