/** Asks GitHub for new releases now and then, so that no visitor's browser has to. nginx calls tick() by itself
 *  (js_periodic in nginx.conf); no request from outside leads here. Until GitHub has answered, and whenever it
 *  doesn't, the site keeps the last good copy, or the one it was built with. */

import fs from 'fs'
import { headers, lists, read, write } from './releases.js'

const minute = 60_000
const hour = 60 * minute
const every = 30 * minute
const built = '/srv/data/releases.json'
const fresh = '/dev/shm/site/data/releases.json'

/** After a failure: 10 minutes, then 20, 40, 80, then every two hours. */
const patience = (failures) => Math.min(10 * minute * 2 ** (failures - 1), 2 * hour)

/** What nginx remembers about each list between two calls. */
const recall = (product) => JSON.parse(ngx.shared.releases.get(product) ?? '{"next":0,"failures":0}')
const remember = (product, state) => ngx.shared.releases.set(product, JSON.stringify(state))

/** How long GitHub itself wants us to wait, if it says so. */
function asked(answer, now) {
  const wait = Number(answer.headers.get('retry-after')) * 1000
  const reset = answer.headers.get('x-ratelimit-remaining') === '0' ? Number(answer.headers.get('x-ratelimit-reset')) * 1000 - now : 0
  return Math.min(Math.max(wait || 0, reset || 0), 6 * hour)
}

/** Puts one product's releases into the file the site reads. A reader sees either the old file or the new one, never half of it. */
function keep(product, releases) {
  const data = JSON.parse(fs.readFileSync(fs.existsSync(fresh) ? fresh : built, 'utf8'))
  if (releases) data[product] = releases
  const checked = Math.min(...Object.keys(lists).map((name) => recall(name).checked ?? Date.parse(data.checked)))
  fs.writeFileSync(`${fresh}.new`, write(checked, data))
  fs.renameSync(`${fresh}.new`, fresh)
}

async function ask(product, now) {
  const before = recall(product)
  // It counts as failed until it has worked, because the next call simply ends one that still hangs.
  const state = { ...before, failures: before.failures + 1 }
  state.next = now + patience(state.failures)
  remember(product, state)
  try {
    // Not compressed, so that the limit in nginx.conf holds for all of it: a packed answer could unpack to any size.
    const answer = await ngx.fetch((process.env.RELEASES_API || 'https://api.github.com') + lists[product], {
      headers: { ...headers, ...(before.etag && { 'If-None-Match': before.etag }) },
    })
    if (answer.status !== 200 && answer.status !== 304) {
      state.next = now + Math.max(patience(state.failures), asked(answer, now))
      throw new Error(`the answer was ${answer.status}`)
    }
    const releases = answer.status === 200 ? read(await answer.text()) : undefined
    remember(product, { ...before, checked: now })
    keep(product, releases)
    remember(product, { next: now + every, failures: 0, checked: now, etag: releases ? answer.headers.get('etag') : before.etag })
  } catch (error) {
    remember(product, state)
    ngx.log(ngx.WARN, `releases: asking GitHub about ${product} failed (${error.message}), next try in ${Math.round((state.next - now) / minute)} minutes`)
  }
}

/** Called every 30 seconds. Asks for one list at most, so that each has the whole time to answer. */
async function tick() {
  // Nothing right after the start: a server that keeps restarting must not keep asking.
  if (ngx.shared.releases.add('started', 'yes')) return
  const now = Date.now()
  const product = Object.keys(lists).find((name) => recall(name).next <= now)
  if (product) await ask(product, now)
}

export default { tick }
