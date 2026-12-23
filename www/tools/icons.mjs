/** Draws the site's icons from public/favicon.svg. Run it after the ruby has changed: node tools/icons.mjs
 *  Browsers that read SVG take the drawing itself; these are for the others, for bookmarks and for home screens. */

import { readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import sharp from 'sharp'

const file = (name) => fileURLToPath(new URL(`../public/${name}`, import.meta.url))
const drawing = await readFile(file('favicon.svg'))
const { background_color: ground } = JSON.parse(await readFile(file('site.webmanifest'), 'utf8'))

/** The ruby, drawn at exactly this size, so that its edges stay sharp. The drawing is 32 units wide at 72 dpi. */
const ruby = (size) =>
  sharp(drawing, { density: (72 * size) / 32 })
    .resize(size, size)
    .png({ compressionLevel: 9 })
    .toBuffer()

/** The ruby in the middle of a filled square. `share` is how much of the width it takes. */
async function onGround(size, share) {
  const stone = Math.round((size * share) / 2) * 2
  return sharp({ create: { width: size, height: size, channels: 3, background: ground } })
    .composite([{ input: await ruby(stone), gravity: 'centre' }])
    .removeAlpha() // iPhones paint see-through parts black
    .png({ compressionLevel: 9 })
    .toBuffer()
}

/** An .ico is a short table of contents with PNG pictures after it. */
function ico(pictures) {
  const contents = Buffer.alloc(6 + 16 * pictures.length)
  contents.writeUInt16LE(1, 2) // an icon, not a cursor
  contents.writeUInt16LE(pictures.length, 4)
  let start = contents.length
  for (const [i, { size, png }] of pictures.entries()) {
    const entry = 6 + 16 * i
    contents.writeUInt8(size, entry)
    contents.writeUInt8(size, entry + 1)
    contents.writeUInt16LE(1, entry + 4)
    contents.writeUInt16LE(32, entry + 6) // bits per pixel
    contents.writeUInt32LE(png.length, entry + 8)
    contents.writeUInt32LE(start, entry + 12)
    start += png.length
  }
  return Buffer.concat([contents, ...pictures.map((picture) => picture.png)])
}

const small = await Promise.all([16, 32, 48].map(async (size) => ({ size, png: await ruby(size) })))
const icons = {
  'favicon.ico': ico(small),
  'icon-192.png': await ruby(192),
  'icon-512.png': await ruby(512),
  // Home screens cut these into their own shape: iPhones a rounded square, Android anything down to a circle
  // of 80 % of the width. The ruby stays well inside.
  'apple-touch-icon.png': await onGround(180, 0.68),
  'icon-maskable-512.png': await onGround(512, 0.6),
}
for (const [name, data] of Object.entries(icons)) {
  await writeFile(file(name), data)
  console.log(name, `${(data.length / 1000).toFixed(1)} kB`)
}
