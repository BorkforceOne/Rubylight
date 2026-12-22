#!/usr/bin/env python3
"""Lists every text that is new or changed since a release, per language, for a last read.

  i18n_changed.py                      count them since the newest v* tag this branch contains
  i18n_changed.py --out DIR            also write one checklist per language to DIR
  i18n_changed.py --since REF          compare with another tag or commit, such as the last read
  i18n_changed.py --lang de --lang ja  only these languages
  i18n_changed.py --translations       also list texts of which only the translation changed

Surfaces: android and android-tv (Nightjar on Android), desktop (Nightjar on computers and
TVs), console (the PC's web pages) and host (the couch menu and the tray). Marks:

  ENGLISH  the English text changed and the translation did not: read these first
  NEW      the English text is new
  BOTH     the English text and the translation changed
  WORDS    only the translation changed (with --translations)
  MISSING  no text in this language, so English shows: a name, or still to translate
"""
import argparse
import collections
import io
import json
import pathlib
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import i18n  # noqa: E402

CONSOLE_REL = pathlib.PurePosixPath('rust/web/i18n/locale')
CANON_TO_CONSOLE = {'pt_BR': 'pt-BR', 'zh': 'zh-Hans', 'zh_TW': 'zh-Hant'}
SURFACES = ('android', 'android-tv', 'desktop', 'console', 'host')
MARKS = ('ENGLISH', 'NEW', 'BOTH', 'WORDS', 'MISSING')
LANGUAGES = tuple(sorted(i18n.CANON_TO_DESKTOP))


def git(root, *args):
    return subprocess.run(['git', '-C', str(root), *args], capture_output=True, check=True).stdout


def newest_tag(root):
    """The newest release tag in this branch's history; candidates (-rc) don't count."""
    return git(root, 'describe', '--tags', '--abbrev=0', '--match', 'v*', '--exclude', '*-*', 'HEAD').decode().strip()


def unpack(root, ref, directory):
    """The language files as they were at `ref`. A folder that did not exist yet is left out."""
    wanted = [str(p) for p in (i18n.ANDROID_REL, i18n.DESKTOP_REL, i18n.HOST_REL, CONSOLE_REL)]
    there = [p for p in wanted if git(root, 'ls-tree', '--name-only', ref, '--', p).strip()]
    if there:
        with tarfile.open(fileobj=io.BytesIO(git(root, 'archive', ref, '--', *there))) as archive:
            archive.extractall(directory, filter='data')


def android_texts(root, folder):
    directory = root / i18n.ANDROID_REL / folder
    if not directory.is_dir():
        return {}
    entries, _ = i18n.load_android_dir(directory, require_translatable_only=True)
    return {
        f'{name}#{part}' if part != '' else name: i18n.android_unescape(text)
        for name, entry in entries.items() for part, text in entry['values'].items()
    }


def load_json(path):
    return i18n.flatten_json(json.loads(path.read_text(encoding='utf-8'))) if path.is_file() else {}


def console_texts(root, lang):
    path = root / CONSOLE_REL / f'{CANON_TO_CONSOLE.get(lang, lang)}.json'
    return json.loads(path.read_text(encoding='utf-8')) if path.is_file() else {}


def english_texts(root):
    """surface -> key -> English. Desktop and console texts are their own keys."""
    tables = {'android': android_texts(root, 'values'), 'android-tv': android_texts(root, 'values-television')}
    tables['host'] = load_json(root / i18n.HOST_REL / 'en.json')
    tables['desktop'], tables['console'] = {}, {}
    for lang in LANGUAGES:
        tables['desktop'].update((key, key) for key in desktop_texts(root, lang))
        tables['console'].update((key, key.partition('##')[0]) for key in console_texts(root, lang))
    return tables


def desktop_texts(root, lang):
    path = i18n.desktop_table_path(root, i18n.CANON_TO_DESKTOP[lang])
    if not path.is_file():
        return {}
    return {row['en']: row['tr'] for row in i18n.parse_jsonl_table(path.read_text(encoding='utf-8'))['entries']}


def translated_texts(root, lang):
    folder = f'values-{i18n.CANON_TO_ANDROID[lang]}'
    return {
        'android': android_texts(root, folder),
        'android-tv': android_texts(root, f'{folder}-television'),
        'desktop': desktop_texts(root, lang),
        'console': console_texts(root, lang),
        'host': load_json(root / i18n.HOST_REL / f'{lang}.json'),
    }


def english_of(table, key):
    """A plural form that only the translation has (Polish `few`) belongs to English `other`."""
    name, found, _ = key.rpartition('#')
    return table.get(key, table.get(f'{name}#other') if found else None)


def compare(english, texts, english_then, texts_then):
    """Rows (mark, surface, key, English, English then, translation, translation then)."""
    rows = []
    for surface in SURFACES:
        now, then = english[surface], english_then[surface]
        for key in dict.fromkeys([*now, *texts[surface]]):
            en, en_then = english_of(now, key), english_of(then, key)
            text, text_then = texts[surface].get(key), texts_then[surface].get(key)
            if en is None:
                continue
            if text is None:
                # Android plurals: a language without the form `one` is complete without it.
                if '#' in key and surface.startswith('android'):
                    continue
                mark = 'MISSING'
            elif en_then is None:
                mark = 'NEW'
            elif en != en_then:
                mark = 'ENGLISH' if text == text_then else 'BOTH'
            elif text != text_then:
                mark = 'WORDS'
            else:
                continue
            rows.append((mark, surface, key, en, en_then, text, text_then))
    return rows


def one_line(text):
    if isinstance(text, dict):  # a console text with plural forms
        return ' || '.join(f'{form}: {one_line(words)}' for form, words in text.items())
    return text.replace('\n', '\\n')


def checklist(lang, since, rows):
    lines = [f'# {lang}: {len(rows)} texts to read, changed since {since}', '']
    for mark in MARKS:
        chosen = [row for row in rows if row[0] == mark]
        if not chosen:
            continue
        lines += [f'## {mark} ({len(chosen)})', '']
        for _, surface, key, en, en_then, text, text_then in chosen:
            lines.append(f'[ ] {surface}' + ('' if key == en else f' {one_line(key)}'))
            if en_then is not None and en_then != en:
                lines.append(f'    was {one_line(en_then)}')
            lines.append(f'    en  {one_line(en)}')
            if text is not None:
                if mark == 'WORDS' and text_then is not None:
                    lines.append(f'    old {one_line(text_then)}')
                lines.append(f'    {lang:<3} {one_line(text)}')
            lines.append('')
    return '\n'.join(lines) + '\n'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--root', type=pathlib.Path, default=i18n.ROOT, help='repository root directory')
    parser.add_argument('--since', metavar='REF', help='tag or commit to compare with')
    parser.add_argument('--lang', action='append', help='only this language; may be given again')
    parser.add_argument('--out', type=pathlib.Path, metavar='DIR', help='write one checklist per language here')
    parser.add_argument('--translations', action='store_true', help='also texts of which only the translation changed')
    args = parser.parse_args(argv)
    languages = [i18n.normalize_locale(lang) for lang in args.lang or LANGUAGES]
    unknown = [lang for lang in languages if lang not in LANGUAGES]
    if unknown:
        parser.error(f'no such language: {", ".join(unknown)}')
    since = args.since or newest_tag(args.root)
    with tempfile.TemporaryDirectory() as directory:
        before = pathlib.Path(directory)
        unpack(args.root, since, before)
        english, english_then = english_texts(args.root), english_texts(before)
        if not english_then['console']:
            print(f'The console had no translations at {since}, so all its texts count as new.')
        for lang in languages:
            rows = compare(english, translated_texts(args.root, lang), english_then, translated_texts(before, lang))
            if not args.translations:
                rows = [row for row in rows if row[0] != 'WORDS']
            counts = collections.Counter(row[0] for row in rows)
            places = collections.Counter(row[1] for row in rows)
            print(f'{lang:<6} {len(rows):>5}  ' + ', '.join(f'{mark} {counts[mark]}' for mark in MARKS if counts[mark])
                  + '  (' + ', '.join(f'{place} {places[place]}' for place in SURFACES if places[place]) + ')')
            if args.out:
                args.out.mkdir(parents=True, exist_ok=True)
                (args.out / f'{lang}.txt').write_text(checklist(lang, since, rows), encoding='utf-8', newline='\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
