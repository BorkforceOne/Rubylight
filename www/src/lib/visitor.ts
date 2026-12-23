/** What kind of device this browser runs on. A guess from what the browser says about itself: it only decides which
 *  download comes first, stays in the browser and is never sent anywhere. */

export type Visitor =
  | 'windows'
  | 'mac'
  | 'linux'
  | 'chromebook'
  | 'android'
  | 'iphone'
  | 'ipad'
  | 'androidtv'
  | 'firetv'
  | 'lgtv'
  | 'samsungtv'
  | 'unknown'

/** The parts of `navigator` the guess is made from. */
interface Says {
  readonly userAgent: string
  readonly platform?: string
  readonly maxTouchPoints?: number
}

/** The first rule that fits wins: TVs and tablets call themselves something else as well. */
export function visitor(says: Says = navigator): Visitor {
  const agent = says.userAgent
  const has = (rule: RegExp) => rule.test(agent)
  const touch = (says.maxTouchPoints ?? 0) > 1

  if (has(/Web0S|webOS\.TV/i)) return 'lgtv'
  if (has(/Tizen/i) && has(/TV/i)) return 'samsungtv'
  if (has(/\bAFT[A-Z0-9]+/)) return 'firetv'
  if (has(/Android/)) return has(/\bTV\b|BRAVIA|Chromecast|GoogleTV/i) ? 'androidtv' : 'android'
  if (has(/iPhone|iPod/)) return 'iphone'
  // an iPad calls itself a Mac, but no Mac has a touchscreen
  if (has(/iPad/) || (has(/Macintosh/) && touch)) return 'ipad'
  if (has(/Macintosh/)) return 'mac'
  if (has(/CrOS/)) return 'chromebook'
  if (has(/Xbox/)) return 'unknown'
  if (has(/Windows NT/)) return 'windows'
  if (has(/Linux/)) return touch && /arm|aarch64/i.test(says.platform ?? '') ? 'android' : 'linux'
  return 'unknown'
}

/** Whether the computer has an ARM processor, as far as the browser tells. Only Chrome and its relatives do. */
export async function onArm(): Promise<boolean> {
  const more = (navigator as { userAgentData?: { getHighEntropyValues?: (names: string[]) => Promise<{ architecture?: string }> } }).userAgentData
  try {
    return (await more?.getHighEntropyValues?.(['architecture']))?.architecture === 'arm'
  } catch {
    return false
  }
}
