/** Draws what the apps' sample library lacks: wide art for four games, and a still of the game that runs behind the Control Center. */

// node tools/shots/art.mjs wide <Rubylight checkout>       the project's own wide scenes, into the demo's files there
// node tools/shots/art.mjs game <folder of the scene list>  a still of this site's game; the site has to run: SITE=http://127.0.0.1:4321
// PLAYWRIGHT=<folder of playwright-core> CHROME=<Chrome or Chromium>
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import sharp from 'sharp'
import { browser, close } from '../../scene/camera.mjs'
import { race } from '../../scene/race.mjs'

const [what, folder] = process.argv.slice(2)
if (!['wide', 'game'].includes(what) || !folder) throw new Error('node tools/shots/art.mjs <wide|game> <folder>')

/** The games by their place in the sample library. Racing Game is the one that runs. */
const wide = { 'racing-game': 2, 'open-world': 3, 'space-sim': 4, 'ocean-explorer': 9 }

try {
  if (what === 'wide') {
    const client = path.resolve(folder, 'client')
    const { wideScenes } = await import(pathToFileURL(path.join(client, 'scripts/demo/covers_wide.mjs')).href)
    const out = path.join(client, 'app/src/debug/assets/demo/wide')
    fs.mkdirSync(out, { recursive: true })
    // 2048 pixels wide: Nightjar for computers takes no larger picture in this test.
    const page = await browser.newPage({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: 1.28 })
    for (const [name, at] of Object.entries(wide)) {
      await page.setContent(`<style>html,body{margin:0;background:#000}svg{display:block}</style>${wideScenes[name]()}`)
      await sharp(await page.screenshot()).jpeg({ quality: 93, chromaSubsampling: '4:4:4' }).toFile(path.join(out, `${at}.jpg`))
    }
  } else {
    const take = await race()
    const frame = await take({ width: 4000, height: 1200, seconds: 4 })
    // The Control Center covers the right side, so the car drives further left.
    await sharp(frame, { limitInputPixels: false }).resize(4000, 1200, { kernel: 'lanczos3' })
      .extract({ left: 1330, top: 0, width: 2133, height: 1200 }).png().toFile(path.join(folder, 'game.png'))
  }
} finally {
  await close()
}
