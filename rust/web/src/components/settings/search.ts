import { sourceText } from '../../lib/i18n';
import { SEARCH_FILLER, SEARCH_WORDS } from '../../lib/schema/search.gen';
import type { Setting } from '../../lib/settings-types';

/** A tab or topic a setting shows under: search matches its name and id. */
export interface Topic {
  id: string;
  label: string;
}

export function searchWords(query: string): string[] {
  return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

export function matchesWords(text: string, words: readonly string[]): boolean {
  const lower = text.toLowerCase();
  return words.every((word) => lower.includes(word));
}

// How a settings search finds and orders settings, by the words people know as well as by ours. The
// rule of Nightjar's settings_search.rs and SettingsSearch.java; all three answer the questions in
// client/protocol/policy/search-questions.json.

const filler = new Set(SEARCH_FILLER);

/** Lower case without accents, and without the marks people leave out: V-Sync, Wi-Fi, 4:4:4. */
const plain = (text: string) =>
  text.normalize('NFKD').toLowerCase().replace(/\p{M}+/gu, '').replace(/[-\u2010-\u2013:'\u2019]/g, '');

/** "monitors" also finds "monitor". */
const singular = (word: string) => (word.length > 3 && /[^s]s$/.test(word) ? word.slice(0, -1) : word);

/** The phrase with a part that starts with the word: "lag" is not in "flag". */
const saying = (phrases: readonly string[], word: string) =>
  phrases.find((phrase) => phrase.split(' ').some((part) => part.startsWith(word)));

function parse(typed: readonly string[]): { whole: string; words: string[] } {
  let all = plain(typed.join(' ')).split(/\s+/).filter(Boolean);
  // Only marks that `plain` drops: they are what was asked for, and nothing has them.
  if (!all.length) all = [...typed];
  const asked = all.filter((word) => !filler.has(word));
  return { whole: all.join(' '), words: (asked.length ? asked : all).map(singular) };
}

/** Its name, the English one too (guides and forum answers use it), and its key. */
const nameOf = (setting: Setting) => plain([setting.label, sourceText(setting.label), setting.key].join('\n'));

/** What users see besides the name, including choices inside menus and category context. */
function textOf(setting: Setting, category: Topic): string {
  const options = setting.control.kind === 'select'
    ? setting.control.options.flatMap((option) => [option.label, option.value])
    : [];
  return plain([
    setting.key.replaceAll('_', ' '), setting.description, setting.details,
    // Broad category descriptions mention unrelated choices (for example all
    // GPU vendors under Encoders), so use the category name and group instead.
    setting.group, setting.inactiveHint, category.label, category.id, ...options,
  ].join('\n'));
}

/**
 * How well a setting answers the search, lower first, or undefined. 0: its name, or a phrase people
 * use for it. 1: every word is in its name or key. 2: in its name or those phrases. 3: anywhere.
 * A setting matches through any of the categories it is shown under (its own and its settings group).
 */
export function settingRank(setting: Setting, categories: readonly Topic[], typed: readonly string[]): number | undefined {
  const { whole, words } = parse(typed);
  if (!words.length) return undefined;
  const phrases = SEARCH_WORDS[setting.key] ?? [];
  if (plain(setting.label) === whole || plain(sourceText(setting.label)) === whole || setting.key === whole || phrases.includes(whole)) return 0;
  const name = nameOf(setting);
  if (words.every((word) => name.includes(word))) return 1;
  if (words.every((word) => name.includes(word) || saying(phrases, word))) return 2;
  return categories.some((category) => {
    const text = textOf(setting, category);
    return words.every((word) => name.includes(word) || saying(phrases, word) || text.includes(word));
  }) ? 3 : undefined;
}

/** The phrase that found a setting where our own texts lack a word: shown, so people learn our name for it. */
export function foundAs(setting: Setting, categories: readonly Topic[], typed: readonly string[]): string | undefined {
  const { whole, words } = parse(typed);
  const phrases = SEARCH_WORDS[setting.key] ?? [];
  const ours = nameOf(setting) + categories.map((category) => textOf(setting, category)).join('\n');
  const missing = words.find((word) => !ours.includes(word));
  if (missing === undefined) return undefined;
  return phrases.includes(whole) ? whole : saying(phrases, missing);
}

/** Every setting the query finds, best first and in schema order within a rank. */
export function searchSettings(
  settings: readonly Setting[],
  categoriesOf: (setting: Setting) => readonly Topic[],
  query: string,
): Setting[] {
  const words = searchWords(query);
  return settings
    .map((setting) => ({ setting, rank: settingRank(setting, categoriesOf(setting), words) }))
    .filter((found): found is { setting: Setting; rank: number } => found.rank !== undefined)
    .sort((a, b) => a.rank - b.rank)
    .map(({ setting }) => setting);
}

/** Whether the search finds a setting under one category. */
export function matchesSetting(setting: Setting, category: Topic, words: readonly string[]): boolean {
  return settingRank(setting, [category], words) !== undefined;
}
