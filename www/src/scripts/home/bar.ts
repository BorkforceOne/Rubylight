/** The bar at the top takes on the light of what it lies over: the dark in which one picture is followed, or the morning at
 *  the page's end, whatever light the rest of the page is in. On a tall window so does the soft edge below the picture. */

export function bar(root: HTMLElement) {
  const head = document.querySelector<HTMLElement>('[data-head]')
  const morning = document.querySelector<HTMLElement>('[data-morning]')
  const [black, tunnel, stage] = ['one', 'tunnel', 'stage'].map((name) => root.querySelector<HTMLElement>(`[data-${name}]`))
  if (!head || !black || !tunnel || !stage) return
  let shown = 0
  const follow = () => {
    const middle = head.offsetHeight / 2
    const { top } = tunnel.getBoundingClientRect()
    head.classList.toggle('in-the-light', !!morning && morning.getBoundingClientRect().top < middle)
    // the window is black before the tunnel's end is there
    head.classList.toggle('in-the-dark', top < innerHeight * 0.36 && black.getBoundingClientRect().bottom > middle)
    // the tunnel gets dark on its first 80 %
    const dark = Math.round(100 * Math.min(1, Math.max(0, (stage.getBoundingClientRect().bottom - top) / (tunnel.offsetHeight * 0.8))))
    if (dark !== shown) stage.style.setProperty('--dark', `${(shown = dark)}%`)
  }
  addEventListener('scroll', follow, { passive: true })
  follow()
}
