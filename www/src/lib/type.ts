/** Small care for how text is set: what belongs together stays on one line, like a number and its unit. */

const units = 'ms|MB|KB|GB|TB|Mbit|Mbps|Gbit|Hz|kHz|MHz|GHz|FPS|fps|px|Mal|Uhr|Grad|Prozent|percent'
const months = 'Januar|Februar|März|April|Mai|Juni|Juli|August|September|Oktober|November|Dezember|January|February|March|May|June|July|October|December'
const names = 'Windows|Android|Version|version|RX|RTX|GTX|Pocket|Deck|OS|webOS|iOS|macOS|Moonlight|Nightjar|Rubylight|Seite|section'

const rules: [RegExp, string][] = [
  [new RegExp(`(\\d) (?=(?:${units})(?![\\p{L}\\d]))`, 'gu'), '$1\u00a0'],
  [/(\d) (?=[%€°])/g, '$1\u00a0'],
  [new RegExp(`(\\d\\.?) (?=(?:${months})(?!\\p{L}))`, 'gu'), '$1\u00a0'],
  [new RegExp(`(?<!\\p{L})((?:${months})) (?=\\d{1,2}(?!\\d))`, 'gu'), '$1\u00a0'],
  [new RegExp(`(?<!\\p{L})((?:${names})) (?=\\d)`, 'gu'), '$1\u00a0'],
]

export const together = (text: string) => rules.reduce((t, [find, put]) => t.replace(find, put), text)

/** The same for a whole page: only what one reads, not what stands in tags, scripts, styles or code. */
export const page = (html: string) =>
  html.replace(/<!--[\s\S]*?-->|<(script|style|pre|code|textarea|title|svg)\b[\s\S]*?<\/\1>|<[^>]*>|[^<]+/gi, (part) => (part.startsWith('<') ? part : together(part)))
