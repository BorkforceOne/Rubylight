/** Puts the answers in the order a person expects. The index counts words; this looks at where they stand: in a title,
 *  in a heading, next to each other, in a guide for players or in a note for developers. */

export interface Candidate {
  /** From the index; only its size next to the others' counts. */
  score: number
  title: string
  /** 'Rubylight › Troubleshooting' */
  place: string
  headings: readonly string[]
  text: string
}

const plain = (text: string) =>
  text
    .toLowerCase()
    .replaceAll(/['’]/g, '')
    .replaceAll('wi-fi', 'wifi')
    .replaceAll(/[^\p{L}\p{N}_]+/gu, ' ')
    .trim()

const small = new Set('a about all am an and any are as at be but by can cannot cant do does doesnt dont for from get gets has have how i if im in into is isnt it its me my no not of off on or our so some than that the their then there they this to too up use using was we what when where which why will with without wont work working works you your'.split(' '))
const trouble = new Set('bad black blurry broken cannot cant choppy crash crashes disconnects doesnt error fail failed fails fix freeze freezes frozen isnt lag laggy lags missing no not problem slow stuck stutter stuttering stutters washed wont wrong'.split(' '))
const inner = /› (For developers|Engineering notes|Project)$/

/** Other words for the same thing: what people type, and what the headings say. */
const same = [
  ['sound', 'audio'],
  ['lag', 'delay', 'latency'],
  ['stutter', 'choppy', 'smooth', 'motion'],
  ['mic', 'microphone'],
  ['gamepad', 'pad', 'controller'],
  ['friend', 'guest', 'together'],
  ['screen', 'picture', 'display', 'monitor'],
  ['install', 'setup'],
]

/** The words that carry the question, as they were typed. "How do I update" asks for "update"; a question of small
 *  words keeps them all. */
export function meaning(question: string): string[] {
  const words = question.split(/\s+/).filter((word) => plain(word))
  const carrying = words.filter((word) => !small.has(plain(word)))
  return carrying.length > 0 ? carrying : words
}

/** "controllers" fits "controller" and "HDR10" fits "hdr", but "bitrate" isn't about bits. */
function fits(word: string, asked: string): boolean {
  if (asked.length < 4) return word.startsWith(asked) && /^(s|\d.*)?$/.test(word.slice(asked.length))
  return word.startsWith(asked) || (word.length > 3 && asked.startsWith(word) && asked.length - word.length < 4)
}

const others = (asked: string) => same.find((group) => group.some((word) => fits(asked, word) || fits(word, asked))) ?? []

/** How much of a question a line holds, from 0 to 1. Another word for the same thing counts a little less. */
export function share(line: string, asked: readonly string[]): number {
  const words = plain(line).split(' ')
  const parts = asked.flatMap((one) => plain(one).split(' '))
  const held = parts.map((part) => (words.some((word) => fits(word, part)) ? 1 : words.some((word) => others(part).some((other) => fits(word, other))) ? 0.9 : 0))
  return parts.length === 0 ? 0 : held.reduce((sum: number, one) => sum + one, 0) / parts.length
}

/** Whether a word the index found is what was asked for. Without a page for a word the index goes by its first letters:
 *  that finds the DualSense for "dualsence", but also a page with "X.Y.Z" for nonsense. */
export function near(found: string, asked: string): boolean {
  const [a, b] = [plain(found).replaceAll(' ', ''), plain(asked).replaceAll(' ', '')]
  let common = 0
  while (common < b.length && a[common] === b[common]) common++
  return common >= b.length * 0.7 || (common >= 3 && /^.?(ing|ed|ers?|e?s)$/.test(b.slice(common)))
}

/** The candidates' places in the list, best first. */
export function rank(question: string, candidates: readonly Candidate[]): number[] {
  const asked = meaning(question)
  const words = plain(question).split(' ')
  const phrase = plain(question)
  const helpless = words.some((word) => trouble.has(word))
  const most = Math.max(...candidates.map(({ score }) => score), Number.MIN_VALUE)
  const value = ({ score, title, place, headings, text }: Candidate) => {
    const best = Math.max(0, ...headings.map((heading) => share(heading, asked)))
    const name = share(title, asked)
    return (
      score / most +
      1.5 * name +
      // "AMD Radeon" before "Radeon RX 6300, 6400 and 6500", when nothing else tells them apart
      (0.1 * name) / plain(title).split(' ').length +
      (best > 0.85 ? best : best / 2) +
      (words.length > 1 && plain(text).includes(phrase) ? 0.5 : 0) +
      (helpless && place.endsWith('Troubleshooting') ? 0.9 : 0) -
      (inner.test(place) ? 2.2 : 0) -
      (place === 'What’s new' ? 1 : 0)
    )
  }
  return candidates
    .map((candidate, at) => ({ at, value: value(candidate) }))
    .sort((a, b) => b.value - a.value)
    .map(({ at }) => at)
}
