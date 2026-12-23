/** Keeps data from somebody's home out of the public pages: network addresses, device serials, e-mail addresses.
 *  Loopback addresses and the hardware addresses that are set aside for documents are always fine. Every other address
 *  of a private network has to be on the list below. */

/** Made-up addresses the guides use as examples, and the names of whole networks. Add one only after making sure
 *  that it was invented for the guide. */
const invented = new Set([
  '192.168.1.20', // the sample PC in the guides
  '192.168.1.21', // a sample device
  '192.168.1.255', // the sample network's broadcast address
  '10.0.2.2', // what the Android emulator calls the PC it runs on, everywhere
  '10.0.0.0',
  '172.16.0.0',
  '192.168.0.0',
  '169.254.0.0',
  '100.64.0.0', // Tailscale's range
  'aa:bb:cc:dd:ee:ff',
])

const ipv4 = /(?<![\w.])(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?!\.?\d)/g
const mac = /(?<![\w:-])(?!00[:-]00[:-]5e[:-]00[:-]53)[0-9a-f]{2}([:-])(?:[0-9a-f]{2}\1){4}[0-9a-f]{2}(?![\w:-])/gi
const serial = /\badb (?:-s )?`?((?=[a-z]*\d)[a-z0-9]{8,20})\b/gi
const mail = /\b[\w.+-]+@(?:[a-z\d-]+\.)+[a-z]{2,}\b/gi

function home(a: number, b: number): boolean {
  return a === 10 || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168) || (a === 169 && b === 254) || (a === 100 && b >= 64 && b < 128)
}

export interface Finding {
  what: 'network address' | 'hardware address' | 'device serial' | 'e-mail address'
  value: string
  line: number
}

/** What a text gives away. Works on Markdown and on finished HTML. */
export function findPrivate(text: string): Finding[] {
  const found: Finding[] = []
  const add = (what: Finding['what'], value: string, at: number) => found.push({ what, value, line: text.slice(0, at).split('\n').length })
  for (const m of text.matchAll(ipv4)) {
    const parts = m.slice(1, 5).map(Number)
    if (parts.every((part) => part < 256) && home(parts[0] ?? 0, parts[1] ?? 0) && !invented.has(m[0])) add('network address', m[0], m.index)
  }
  for (const m of text.matchAll(mac)) if (!invented.has(m[0].toLowerCase())) add('hardware address', m[0], m.index)
  for (const m of text.matchAll(serial)) add('device serial', m[1] ?? '', m.index)
  for (const m of text.matchAll(mail)) if (!/@(?:[\w-]+\.)*example\.\w+$|^git@/i.test(m[0])) add('e-mail address', m[0], m.index)
  return found
}

const instead: Record<Finding['what'], string> = {
  'network address': 'Write 192.168.1.20 for the PC or 192.168.1.21 for a device in its place',
  'hardware address': 'Write 00:00:5E:00:53:01 in its place',
  'device serial': 'Leave it out',
  'e-mail address': 'Leave it out',
}

/** Where a finding is and what to do about it. The value itself stays out of the build's log. */
export const describe = ({ what, value, line }: Finding) => `line ${line} shows somebody’s ${what} (${value.slice(0, 2)}…). ${instead[what]}, or name it as an exception in src/docs/private.ts.`
