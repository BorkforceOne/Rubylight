/** Who runs this site: name, address and contact for /legal/ and /privacy/. This is personal data, so it is never in
 *  the repository. The build reads it from its environment:
 *
 *    SITE_OWNER_NAME     first and last name, or the company with its legal form
 *    SITE_OWNER_STREET   street and number, no P.O. box
 *    SITE_OWNER_CITY     postcode and city
 *    SITE_OWNER_COUNTRY  two letters, such as DE; the pages write it out in their language
 *    SITE_OWNER_MAIL     an e-mail address that somebody reads
 *    SITE_OWNER_PHONE    a phone number, as +49 …, or "no"
 *    SITE_OWNER_CONTACT  another quick way to reach you, such as a form or a chat, as an https address, or "no". Beside
 *                        SITE_OWNER_PHONE=no it is an address, or "only-mail"
 *    SITE_OWNER_TAX      the VAT number (USt-IdNr.) or the Wirtschafts-Identifikationsnummer, or "no" if you have none
 *
 *  Without them the pages show marked gaps. A build for the public (SITE_RELEASE=1) stops instead. "no" leaves a line
 *  out on purpose. German law (section 5 DDG) wants a second quick way beside the e-mail address; whoever runs the site
 *  without one says so with "only-mail", so that nobody forgets it by accident. */

import type { Lang } from '../i18n/routes.ts'

export const variables = {
  name: 'SITE_OWNER_NAME',
  street: 'SITE_OWNER_STREET',
  city: 'SITE_OWNER_CITY',
  country: 'SITE_OWNER_COUNTRY',
  mail: 'SITE_OWNER_MAIL',
  phone: 'SITE_OWNER_PHONE',
  contact: 'SITE_OWNER_CONTACT',
  tax: 'SITE_OWNER_TAX',
} as const

export type Field = keyof typeof variables
/** Empty is what was left out on purpose. */
export type Owner = Partial<Record<Field, string>>

const mayBeLeftOut: ReadonlySet<Field> = new Set(['phone', 'contact', 'tax'])

/** What is wrong with a value, for those where a slip is likely. */
const rules: { [key in Field]?: [rule: RegExp, meant: string] } = {
  street: [/^(?!.*(postfach|p\.?\s?o\.?\s?box)).*\d/i, 'a street with its number, not a P.O. box'],
  country: [/^[A-Z]{2}$/, 'two capital letters, such as DE'],
  mail: [/^[^\s@]+@[^\s@]+\.[^\s@]+$/, 'one e-mail address'],
  phone: [/^\+\d[\d ()/-]{5,}$/, 'a phone number that starts with + and the country code, or "no"'],
  contact: [/^https:\/\/[^\s"<>]+$/, 'an address that starts with https://, or "no"'],
  tax: [/^[A-Z]{2}[\dA-Z]{2,12}(-\d{5})?$/, 'a number such as DE123456789, or "no"'],
}

/** Reads the owner's details. Throws for a public build when something is missing or can't be right. */
export function owner(environment: Record<string, string | undefined> = process.env): Owner {
  const found: Owner = {}
  const problems: string[] = []
  for (const field of Object.keys(variables) as Field[]) {
    const value = environment[variables[field]]?.trim()
    if (field === 'contact' && value === 'no' && found.phone === '') {
      problems.push(`${variables.phone} and ${variables.contact} are both "no", but section 5 DDG wants a second quick way beside the e-mail address. To go without one, set ${variables.contact}=only-mail`)
    }
    if ((value === 'no' && mayBeLeftOut.has(field)) || (field === 'contact' && value === 'only-mail')) {
      found[field] = ''
      continue
    }
    const [rule, meant] = rules[field] ?? []
    if (!value) problems.push(`${variables[field]} is missing`)
    else if (rule && !rule.test(value)) problems.push(`${variables[field]} should be ${meant}`)
    if (value) found[field] = value
  }
  if (environment['SITE_RELEASE'] === '1' && problems.length) {
    throw new Error(`The legal notice isn't complete, so this build can't go public:\n  ${problems.join('\n  ')}\nSet these in the environment of the build, never in a file of the repository (src/data/imprint.ts explains each).`)
  }
  return found
}

/** 'DE' as "Germany" or „Deutschland“. Anything else stays as it is. */
export const country = (code: string, lang: Lang) => (/^[A-Z]{2}$/.test(code) ? (new Intl.DisplayNames([lang], { type: 'region' }).of(code) ?? code) : code)

const numbers = (text: string) => Array.from(text, (letter) => `&#${letter.codePointAt(0)};`)

/** Every character as its number, with an empty comment in the middle. A browser shows and copies the plain text,
 *  with or without scripts; a program that searches pages for addresses doesn't find one. */
function coded(text: string): string {
  const all = numbers(text)
  const middle = Math.ceil(all.length / 2)
  return `${all.slice(0, middle).join('')}<!---->${all.slice(middle).join('')}`
}

/** A link that opens the mail program. Its letters are written as %61, which every mail program reads. */
export function mailLink(mail: string): string {
  const target = Array.from(new TextEncoder().encode(mail), (byte) => (byte === 0x40 ? '&#64;' : `%${byte.toString(16).padStart(2, '0')}`))
  return `<a href="${numbers('mailto:').join('')}${target.join('')}">${coded(mail)}</a>`
}

/** A link that calls. "+49 (0) 30" is dialled as +4930. */
export const phoneLink = (phone: string) => `<a href="${numbers(`tel:${phone.replace(/\(0\)|[^\d+]/g, '')}`).join('')}">${coded(phone)}</a>`

/** A form or a chat, shown without the parts of the address nobody types. */
export const contactLink = (address: string) => `<a href="${address.replaceAll('&', '&amp;')}">${address.replace(/^https:\/\/(www\.)?|\/$/g, '').replaceAll('&', '&amp;')}</a>`

/** The two numbers a business may have look alike, except that one ends in five more digits. */
export const taxName = (number: string, lang: Lang) =>
  /-\d{5}$/.test(number) ? { en: 'Business ID (W-IdNr.)', de: 'Wirtschafts-Identifikationsnummer' }[lang] : { en: 'VAT ID', de: 'Umsatzsteuer-Identifikationsnummer' }[lang]
