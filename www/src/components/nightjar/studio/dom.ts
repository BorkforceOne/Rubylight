/** Small tools for studio.ts: writing into the page only what changed, and following a finger. */

import type { Point } from '@/lib/pad.ts'

export function set(element: Element | null | undefined, values: Record<string, string | number>) {
  if (element) for (const [name, value] of Object.entries(values)) element.setAttribute(name, String(value))
}

export function write(element: Element | null | undefined, text: string) {
  if (element && element.textContent !== text) element.textContent = text
}

/** Where a pointer is, in a drawing's own units. */
export function spot(box: SVGSVGElement, event: PointerEvent): Point {
  const matrix = box.getScreenCTM()
  if (!matrix) return [0, 0]
  const at = new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse())
  return [at.x, at.y]
}

/** Follows a finger from where it takes hold until it lets go. `held` is what shows that it's held. */
export function drag(target: Element | null | undefined, box: SVGSVGElement | null | undefined, held: Element | null | undefined, move: (at: Point) => void) {
  if (!(target instanceof SVGElement) || !box) return
  target.addEventListener('pointerdown', (event) => {
    if (event.button) return
    event.preventDefault()
    event.stopPropagation()
    target.setPointerCapture(event.pointerId)
    held?.classList.add('held')
  })
  target.addEventListener('pointermove', (event) => {
    if (target.hasPointerCapture(event.pointerId)) move(spot(box, event))
  })
  target.addEventListener('lostpointercapture', () => held?.classList.remove('held'))
  target.addEventListener('pointerenter', () => held?.classList.add('near'))
  target.addEventListener('pointerleave', () => held?.classList.remove('near'))
}
