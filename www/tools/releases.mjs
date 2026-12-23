/** Gets the newest releases from GitHub for the next build: node tools/releases.mjs, normally as npm run releases.
 *  - src/data/releases.json holds what can be downloaded. The running server keeps its own copy fresh (deploy/refresh.js).
 *  - src/docs/release-dates.json holds the day of every version, also of those GitHub's list no longer reaches.
 *  Only two sound answers change the files. */

import { readFile, rename, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { headers, lists, read, readAll, write } from '../deploy/releases.js'

async function replace(file, text) {
  await writeFile(`${file}.new`, text)
  await rename(`${file}.new`, file)
}

export async function refresh(file, days, api = 'https://api.github.com') {
  const answers = await Promise.all(
    Object.entries(lists).map(async ([product, list]) => {
      const answer = await fetch(api + list, { headers, signal: AbortSignal.timeout(30_000) })
      if (!answer.ok) throw new Error(`GitHub answered ${answer.status} for ${product}`)
      return [product, await answer.text()]
    }),
  )
  const data = Object.fromEntries(answers.map(([product, answer]) => [product, read(answer)]))
  const dates = JSON.parse(await readFile(days, 'utf8'))
  for (const [product, answer] of answers) {
    const seen = Object.fromEntries(readAll(answer).map(({ tag, date }) => [tag.slice(1), date.slice(0, 10)]))
    // New versions come first, as in the list they are added to.
    dates[product] = { ...seen, ...dates[product], ...seen }
  }
  await replace(file, write(Date.now(), data))
  await replace(days, `${JSON.stringify(dates, null, 2)}\n`)
  return data
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { rubylight, nightjar } = await refresh(fileURLToPath(new URL('../src/data/releases.json', import.meta.url)), fileURLToPath(new URL('../src/docs/release-dates.json', import.meta.url)))
  console.log(`Rubylight ${rubylight[0].tag}, Nightjar ${nightjar[0].tag}`)
}
