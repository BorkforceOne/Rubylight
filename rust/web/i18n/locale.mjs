// The language files, i18n/locale/<language>.json: English text to translation, one line each.
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** The languages Nightjar speaks, by their BCP 47 names. */
export const LANGUAGES = ['de', 'es', 'fr', 'it', 'ja', 'ko', 'pl', 'pt-BR', 'ru', 'tr', 'uk', 'vi', 'zh-Hans', 'zh-Hant'];

export const localePath = (language) => fileURLToPath(new URL(`./locale/${language}.json`, import.meta.url));

/** As `textId` in src/lib/text-id.ts, which the page uses; I18n.test.mjs compares the two. */
export function textId(text) {
  let hash = 0x811c9dc5;
  for (let at = 0; at < text.length; at++) hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193);
  return (hash >>> 0).toString(36);
}

export function readLocale(language) {
  try {
    return JSON.parse(readFileSync(localePath(language), 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') return {};
    throw new Error(`${language}.json: ${error.message}`);
  }
}

/** Sorted, one text per line, so two branches rarely touch the same lines. */
export function writeLocale(language, entries) {
  const rows = Object.keys(entries).sort().map((key) => `${JSON.stringify(key)}: ${JSON.stringify(entries[key])}`);
  writeFileSync(localePath(language), `{\n${rows.join(',\n')}\n}\n`);
}

/** Values (`{name}`, `<name/>`) and the tags of inline elements; `<Company>` in a sentence is only words. */
const MARK = /\{\w+\}|<\/?[a-z]+\d*>|<\w+\/>/g;
export const marks = (text) => (text.match(MARK) ?? []).sort();
const forms = new Map();
/** The plural forms a language needs for whole numbers. */
export function pluralForms(language) {
  if (!forms.has(language)) forms.set(language, new Set(Array.from({ length: 201 }, (_, n) => new Intl.PluralRules(language).select(n))));
  return forms.get(language);
}

/** What is wrong with a translation; empty when it can be shown. */
export function flaws(language, key, value) {
  const [english] = key.split('##');
  const [one, many] = english.split(' || ');
  if (many === undefined) {
    if (typeof value !== 'string' || !value.trim()) return ['not a text'];
    return same(one, value) ? [] : [`needs exactly ${marks(one).join(' ') || 'no placeholders'}`];
  }
  if (!value || typeof value !== 'object') return [`needs the forms ${[...pluralForms(language)].join(', ')}`];
  const out = [];
  for (const form of pluralForms(language)) if (typeof value[form] !== 'string' || !value[form].trim()) out.push(`the form "${form}" is missing`);
  for (const [form, text] of Object.entries(value)) {
    if (!['zero', 'one', 'two', 'few', 'many', 'other'].includes(form)) out.push(`"${form}" is no plural form`);
    // A singular may leave the number out ("one game"), every other form names what English names.
    else if (typeof text === 'string' && !same(many, text) && !(form === 'one' && same(one, text))) out.push(`the form "${form}" needs exactly ${marks(many).join(' ')}`);
  }
  return out;
}

const same = (english, translation) => {
  const wanted = new Set(marks(english));
  const given = marks(translation);
  // A value may be said twice, but none may be missing or invented, and tags must nest.
  return given.every((mark) => wanted.has(mark)) && [...wanted].every((mark) => given.includes(mark)) && nested(translation);
};

function nested(text) {
  let open = '';
  for (const [, close, name] of text.matchAll(/<(\/?)([a-z]+\d*)>/g)) {
    if (close ? open !== name : open) return false;
    open = close ? '' : name;
  }
  return !open;
}
