/** The answers outside the guides that the help search knows too: every card and device on /works/, and the steps on the
 *  PC. Each one is a record of its own and leads straight to its place. */

import { pcText } from '../components/downloads/pc-text.ts'
import { plain, topics } from '../data/works.ts'
import { to } from '../i18n/routes.ts'
import { shared } from '../i18n/shared.ts'

export interface Answer {
  address: string
  title: string
  /** The page it stands on. */
  place: string
  html: string
  /** Other words for its title. */
  label?: string
}

/** Names people type that the answers themselves don't use. */
const also: Readonly<Record<string, string>> = {
  'android-tv': 'A Chromecast with Google TV and an NVIDIA Shield TV count as well.',
  'fire-tv': 'This is for the Fire TV Stick (Firestick), the Cube and TVs with Fire TV.',
  'hdr-greyed-out': 'This is for games in which HDR is greyed out.',
}

const lines = (tag: 'p' | 'li', texts: readonly (string | undefined)[]) => texts.map((text) => (text ? `<${tag}>${text}</${tag}>` : '')).join('')

const works = topics.map(({ id, name, verdict, short, steps, notes = [] }): Answer => {
  const todo = [...steps, ...notes].map(({ en, code, copy }) => [en, code?.en, copy].filter(Boolean).join(' '))
  return { address: to('works', 'en', id), title: name.en, place: shared.en.nav.works, html: plain(lines('p', [verdict?.en, short.en, also[id]]) + lines('li', todo)) }
})

const { title: place, open, setup, change, account, device, pair, play, dark } = pcText.en
const pc = [
  { id: 'open', title: open.title, label: open.dialog.title, texts: [open.dialog.title, ...open.text, open.dialog.text, open.small] },
  { id: 'setup', title: setup.title, texts: [...setup.text, setup.small, ...setup.questions.flatMap(({ says, means }) => [says, means]), setup.old, setup.oldText] },
  { id: 'switching', title: change.title, texts: [change.text, ...[change.replace, change.keep].flatMap(({ button, text, small }) => [button, text, small])] },
  { id: 'account', title: account.title, texts: [...account.text, account.small] },
  { id: 'device', title: device.title, texts: [device.open, 'rubylight.de/nightjar', device.moonlight] },
  { id: 'pair', title: pair.title, texts: [...pair.text, ...[pair.scan, pair.pin].flatMap((way) => [way.title, way.for, way.text])] },
  { id: 'play', title: play.title, texts: [...play.text, play.small] },
  { id: 'monitors', title: dark.title, texts: [dark.text, dark.path.join(' → ')] },
].map(({ id, texts, ...step }): Answer => ({ address: to('pc', 'en', id), place, html: lines('p', texts), ...step }))

export const answers: readonly Answer[] = [...works, ...pc]
