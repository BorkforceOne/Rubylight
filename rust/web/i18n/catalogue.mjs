// Every text of the console with its places, read from the sources.
import { readFileSync, readdirSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { transform } from './transform.mjs';

export const SRC = fileURLToPath(new URL('../src/', import.meta.url));

/** Tables shared with the host, whose rows carry a label and a description (`translated` in src/lib/i18n.ts). */
const TABLES = { 'lib/stream_presets.json': 'presets', 'lib/radeon_profiles.json': 'profiles' };

/** The texts of one table; none for any other file. */
export function tableTexts(file) {
  if (!Object.hasOwn(TABLES, file)) return [];
  const rows = JSON.parse(readFileSync(join(SRC, file), 'utf8'))[TABLES[file]];
  return rows.flatMap((row) => ['label', 'description'].filter((name) => row[name]).map((name) => ({ key: row[name], file, line: 1, kind: 'script', place: `${name} of ${row.id}` })));
}

/**
 * The component gallery is a page for developers; `neutral` works on the host's English; the search
 * words are what people type, so none of them is a text to translate one by one.
 */
const SKIP = /^design\/|^lib\/neutral\.ts$|^lib\/schema\/search\.gen\.ts$/;

export function sources(dir = SRC) {
  const found = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) found.push(...sources(path));
    else if (/\.(svelte|ts)$/.test(entry.name) && !entry.name.endsWith('.d.ts')) found.push(path);
  }
  return found.sort();
}

export const nameIn = (path) => relative(SRC, path).replaceAll('\\', '/');
export const translated = (file) => !SKIP.test(file) && file !== 'lib/i18n.ts';

/** `{ texts: Map<key, [{file, line, kind, args, source}]>, weak, notes }` */
export function catalogue() {
  const texts = new Map();
  const weak = [];
  const notes = [];
  for (const path of sources()) {
    const file = nameIn(path);
    if (!translated(file)) continue;
    const result = transform(readFileSync(path, 'utf8'), { file, runtime: '' });
    for (const { key, ...place } of result.messages) {
      if (!texts.has(key)) texts.set(key, []);
      texts.get(key).push(place);
    }
    weak.push(...result.weak);
    notes.push(...result.notes);
  }
  for (const file of Object.keys(TABLES)) {
    for (const { key, ...place } of tableTexts(file)) {
      if (!texts.has(key)) texts.set(key, []);
      texts.get(key).push(place);
    }
  }
  return { texts, weak, notes };
}
