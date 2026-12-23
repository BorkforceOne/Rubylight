/** Turns GitHub's release lists into the site's download data; its form is described in src/data/releases.ts.
 *  The build (tools/releases.mjs, in Node) and the running server (refresh.js, inside nginx) both use this file,
 *  so the same answer from GitHub always gives the same data. */

/** What to ask GitHub's API for. Rubylight's list also holds many previews, so it has to be longer to reach six finished releases. */
export const lists = {
  rubylight: '/repos/RamazanKara/Rubylight/releases?per_page=40',
  nightjar: '/repos/RamazanKara/nightjar/releases?per_page=15',
}

/** Nothing here says who asks. The name GitHub demands of every program (User-Agent) is "node" or "nginx-js", as these two send it by themselves. */
export const headers = { Accept: 'application/vnd.github+json' }

const most = 6
const finished = /^v\d+\.\d+\.\d+$/
const plain = /^[\w.+-]+$/
/** For developers and the stores, not for visitors. */
const inner = /^SHA256SUMS|mapping\.txt$|debug-symbols|\.aab$/

const numbers = (tag) => tag.slice(1).split('.').map(Number)
const newestFirst = (a, b) => {
  const [x, y] = [numbers(a.tag), numbers(b.tag)]
  return y[0] - x[0] || y[1] - x[1] || y[2] - x[2]
}
const byName = (a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1)

/** All finished releases in one of GitHub's answers, newest first. Throws if there are none, so that nothing good is replaced by it. */
export function readAll(answer) {
  const releases = JSON.parse(answer)
    .filter((release) => !release.draft && !release.prerelease && finished.test(release.tag_name))
    .map((release) => ({
      tag: release.tag_name,
      date: new Date(release.published_at).toISOString().replace('.000', ''),
      files: release.assets
        .filter((file) => file.state === 'uploaded' && file.size > 0 && plain.test(file.name) && !inner.test(file.name))
        .map((file) => ({ name: file.name, size: file.size }))
        .sort(byName),
    }))
    .filter((release) => release.files.length)
    .sort(newestFirst)
  if (!releases.length) throw new Error('no finished release in the answer')
  return releases
}

/** The releases the site offers. */
export const read = (answer) => readAll(answer).slice(0, most)

/** The file as the site reads it. `checked` says when GitHub last confirmed both lists. */
export function write(checked, { rubylight, nightjar }) {
  return `${JSON.stringify({ checked: new Date(checked).toISOString().replace(/\.\d+/, ''), rubylight, nightjar }, null, 2)}\n`
}
