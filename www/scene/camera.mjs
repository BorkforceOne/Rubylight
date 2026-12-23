/** What the scripts here share that take pictures of the paper house: a browser, and how a picture is saved.
 *
 *  They need a running site (npm run dev), playwright-core, a Chrome or Chromium with a graphics card, and avifenc:
 *  SITE=<the site's address> PLAYWRIGHT=<its folder> CHROME=<the program> QUALITY=<0 to 100> */

import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import sharp from 'sharp'

const { SITE = 'http://127.0.0.1:4321', PLAYWRIGHT = 'playwright-core', CHROME: executablePath, QUALITY = '72' } = process.env
export const site = SITE.replace(/\/$/, '')

const { chromium } = await import(isAbsolute(PLAYWRIGHT) ? pathToFileURL(join(PLAYWRIGHT, 'index.mjs')).href : PLAYWRIGHT)
export const browser = await chromium.launch({ ...(executablePath && { executablePath }), headless: true, args: ['--use-angle=vulkan', '--enable-features=Vulkan', '--ignore-gpu-blocklist'] })
const work = mkdtempSync(join(tmpdir(), 'scene-'))

/** A place in this folder's neighbourhood. */
export const at = (path) => fileURLToPath(new URL(path, import.meta.url))

/** An empty page of the site that doesn't load itself again when somebody edits something. */
export async function empty(viewport) {
  const page = await browser.newPage({ viewport })
  page.on('pageerror', (error) => console.log('error in the page:', error.message))
  await page.goto(`${site}/world/stage.json`)
  await page.evaluate(() => (document.documentElement.innerHTML = '<body style="margin:0;background:#000;overflow:hidden"><canvas style="display:block"></canvas></body>'))
  return page
}

/** The plainest kind of AVIF, 8 bits and 4:2:0: some iPhones leave others blank. `picture` is a PNG, as a data URL or in memory. */
export async function save(picture, file, width) {
  const png = join(work, 'picture.png')
  await sharp(toBuffer(picture), { limitInputPixels: false }).resize({ width, kernel: 'lanczos3' }).removeAlpha().png({ compressionLevel: 1 }).toFile(png)
  execFileSync('avifenc', ['-q', QUALITY, '-s', '3', '-d', '8', '-y', '420', '-j', '4', '--ignore-exif', '--ignore-xmp', '--ignore-icc', png, file], { stdio: 'ignore' })
  report(file)
}
export const toBuffer = (picture) => (typeof picture === 'string' ? Buffer.from(picture.split(',')[1], 'base64') : picture)
export const report = (file) => console.log(file.split('/').slice(-2).join('/'), `${Math.round(statSync(file).size / 1024)} KB`)

export async function close() {
  await browser.close()
  rmSync(work, { recursive: true, force: true })
}
