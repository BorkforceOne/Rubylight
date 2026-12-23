/** Lets the visitor take the wheel on the home page's television, and get up again. */

import type { Show } from '@/engine/show.ts'
import { Hands } from '../hands.ts'

/** `enter` and `leave` are told when the visitor sits down and gets up. */
export function wheel(button: HTMLButtonElement, stage: HTMLElement, show: Show, enter: () => void, leave: () => void) {
  let loop = 0
  let seated = false
  const hands = new Hands(stage, stop)

  function read() {
    show.hands = hands.read()
    if (seated) loop = requestAnimationFrame(read)
    else show.hands = null
  }

  function start() {
    seated = true
    hands.take()
    show.journey.seated = true
    enter()
    read()
    show.wake()
  }

  function stop() {
    if (!seated) return
    seated = false
    cancelAnimationFrame(loop)
    hands.rest()
    show.journey.seated = false
    show.hands = null
    leave()
    show.wake()
  }

  button.addEventListener('click', () => (seated ? stop() : start()))
  return { stop }
}
