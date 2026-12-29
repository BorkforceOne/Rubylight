/** Draws what the apps' sample library lacks: a still of the game that runs behind the Control Center. */

// node tools/shots/art.mjs <folder of the scene list>   the site has to run: SITE=http://127.0.0.1:4321
// PLAYWRIGHT=<folder of playwright-core> CHROME=<Chrome or Chromium>
import path from 'node:path'
import sharp from 'sharp'
import { close } from '../../scene/camera.mjs'
import { race } from '../../scene/race.mjs'

const [folder] = process.argv.slice(2)
if (!folder) throw new Error('node tools/shots/art.mjs <folder of the scene list>')

try {
  const take = await race()
  // The Control Center lies along the lower edge, with its pill at the left: the car drives in the middle, above both.
  const frame = await take({ width: 2133, height: 1200, seconds: 2, seed: 3, shift: 0.1 })
  await sharp(frame, { limitInputPixels: false }).resize(2133, 1200, { kernel: 'lanczos3' }).png().toFile(path.join(folder, 'still.png'))
} finally {
  await close()
}
