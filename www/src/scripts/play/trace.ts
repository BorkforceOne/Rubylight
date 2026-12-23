/** Two lines that show the delay as a distance: what the hands did, and below it what reached the car. */

import type { Delay } from '@/engine/delay.ts'

/** How much of the past the lines show, in milliseconds. */
const past = 2400

export class Trace {
  private readonly canvas: HTMLCanvasElement
  private readonly pen: CanvasRenderingContext2D | null

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas
    this.pen = canvas.getContext('2d')
  }

  draw(line: Delay, now: number, delay: number) {
    const { canvas, pen } = this
    const [w, h] = [canvas.clientWidth, canvas.clientHeight]
    if (!pen || !w) return
    const dense = Math.min(devicePixelRatio, 2)
    if (canvas.width !== Math.round(w * dense)) {
      canvas.width = Math.round(w * dense)
      canvas.height = Math.round(h * dense)
    }
    pen.setTransform(dense, 0, 0, dense, 0, 0)
    pen.clearRect(0, 0, w, h)
    pen.lineWidth = 2.5
    pen.lineJoin = 'round'
    for (const [late, colour] of [[delay, '#ff8a5c'], [0, '#f6f5f8']] as const) {
      pen.strokeStyle = colour
      pen.beginPath()
      for (let x = 0; x <= w; x += 2) {
        const steer = line.read(now - past * (1 - x / w) - late)[0] ?? 0
        const y = h / 2 - steer * (h / 2 - 4)
        if (x) pen.lineTo(x, y)
        else pen.moveTo(x, y)
      }
      pen.stroke()
    }
  }
}
