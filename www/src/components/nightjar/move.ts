/** Moves the game between the two rooms of Move.astro, as "Continue here" does between two devices. */

for (const rooms of document.querySelectorAll<HTMLElement>('[data-move]')) {
  const all = [...rooms.querySelectorAll<HTMLElement>('[data-room]')]
  const play = (name: string) => {
    for (const room of all) {
      const here = room.dataset['room'] === name
      room.classList.toggle('on', here)
      const button = room.querySelector('button')
      if (button) button.hidden = here
    }
  }
  play('tv')
  rooms.addEventListener('click', (event) => {
    const button = (event.target as Element).closest<HTMLElement>('[data-take]')
    if (!button) return
    play(button.dataset['take'] ?? 'tv')
    // The button that was pressed is gone now: the other one takes over the keyboard's place, in view. After a mouse or a
    // finger the page stays where the game has just arrived.
    rooms.querySelector<HTMLButtonElement>('button:not([hidden])')?.focus({ preventScroll: event.detail > 0 })
  })
}
