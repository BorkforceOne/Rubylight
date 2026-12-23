/** Stills of the racing game, for the pages and for the pictures of the apps (tools/shots/art.mjs). */

import { empty, toBuffer } from './camera.mjs'

/** Opens the game. The answer takes a still: its size, where on the road it is (`s`, in metres), after how many seconds,
 *  among which other cars (`seed`), and how far the road stands aside (`shift`). */
export async function race() {
  const page = await empty({ width: 800, height: 600 })
  await page.evaluate(async () => {
    const [{ Drive }, { Game }] = await Promise.all(['drive', 'game'].map((name) => import(/* @vite-ignore */ `/src/engine/${name}.ts`)))
    const canvas = document.querySelector('canvas')
    const gl = canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true })
    const game = new Game(gl, await (await fetch('/world/car.bin')).arrayBuffer(), 640, 360, 4)
    for (let i = 0; i < 400 && !game.ready(); i++) await new Promise((done) => setTimeout(done, 16))
    window.take = ({ width, height, seconds = 1, s = 400, seed = 11, shift = 0 }) => {
      // drawn at twice the size where the card can do that: smoother edges than the game itself has
      const k = Math.max(width, height) * 2 > gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) ? 1 : 2
      ;[canvas.width, canvas.height] = [width * k, height * k]
      game.size(canvas.width, canvas.height)
      Object.assign(game, { cameraX: null, clock: 0 })
      const drive = new Drive(seed)
      for (const other of drive.others) other.s += s - drive.s
      drive.s = s
      for (let i = 0; i < seconds * 60; i++) drive.step(1 / 60, null)
      game.draw(drive, 0, 0, 0, shift)
      const from = gl.createFramebuffer()
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, from)
      gl.framebufferTexture2D(gl.READ_FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, game.texture, 0)
      gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null)
      gl.blitFramebuffer(0, 0, canvas.width, canvas.height, 0, 0, canvas.width, canvas.height, gl.COLOR_BUFFER_BIT, gl.NEAREST)
      gl.deleteFramebuffer(from)
      return canvas.toDataURL('image/png')
    }
  })
  return async (view) => toBuffer(await page.evaluate((view) => window.take(view), view))
}
