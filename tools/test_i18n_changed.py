"""Tests for tools/i18n_changed.py: a small repository with a tag, then edits of every kind."""

import contextlib
import io
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import i18n  # noqa: E402
import i18n_changed  # noqa: E402

GIT = ['git', '-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false']


class ChangedTextsTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = pathlib.Path(directory.name).resolve()
        self.git('init', '-q')
        self.android({'same': 'Same', 'edited': 'Old words', 'both': 'Then'}, {'same': 'Gleich', 'edited': 'Alte Worte', 'both': 'Damals'})
        self.desktop([['Quit', 'Beenden'], ['Sound', 'Klang']])
        self.commit('v1.0.0')
        self.git('tag', 'v1.0.1-rc.1')

    def git(self, *args):
        subprocess.run([*GIT, *args], cwd=self.root, check=True, capture_output=True)

    def write(self, path, text):
        path = self.root / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding='utf-8', newline='\n')

    def android(self, english, german):
        for folder, texts in (('values', english), ('values-de', german)):
            rows = ''.join(f'<string name="{name}">{text}</string>\n' for name, text in texts.items())
            self.write(i18n.ANDROID_REL / folder / 'strings.xml', f'<resources>\n{rows}</resources>\n')

    def desktop(self, pairs):
        rows = '\n'.join(json.dumps(pair, ensure_ascii=False) for pair in pairs)
        self.write(i18n.DESKTOP_REL / 'de.jsonl', rows + '\n')

    def commit(self, tag):
        self.git('add', '-A')
        self.git('commit', '-qm', tag)
        self.git('tag', tag)

    def run_tool(self, *args):
        out = self.root / 'out'
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            self.assertEqual(i18n_changed.main(['--root', str(self.root), '--lang', 'de', '--out', str(out), *args]), 0)
        return printed.getvalue(), (out / 'de.txt').read_text(encoding='utf-8')

    def section(self, text, mark):
        return text.partition(f'## {mark} (')[2].partition('\n## ')[0]

    def test_an_untouched_language_has_nothing_to_read(self):
        printed, text = self.run_tool()
        self.assertIn('0 texts to read, changed since v1.0.0', text)
        self.assertNotIn('[ ]', text)

    def test_each_kind_of_change_has_its_own_mark(self):
        self.android(
            {'same': 'Same', 'edited': 'New words', 'both': 'Now', 'added': 'Added', 'untold': 'Untold'},
            {'same': 'Gleich', 'edited': 'Alte Worte', 'both': 'Jetzt', 'added': 'Neu'})
        self.desktop([['Quit', 'Beenden'], ['Sound', 'Ton'], ['Wake', 'Wecken']])
        self.write(i18n_changed.CONSOLE_REL / 'de.json', json.dumps({'Open##verb': 'Öffnen', '{n} game || {n} games': {'one': '{n} Spiel', 'other': '{n} Spiele'}}))
        printed, text = self.run_tool()
        self.assertIn('all its texts count as new', printed)
        stale = self.section(text, 'ENGLISH')
        self.assertIn('was Old words', stale)
        self.assertIn('en  New words', stale)
        self.assertIn('de  Alte Worte', stale)
        self.assertEqual(stale.count('[ ]'), 1)
        new = self.section(text, 'NEW')
        for expected in ('de  Neu', 'de  Wecken', 'en  Open\n', 'one: {n} Spiel || other: {n} Spiele'):
            self.assertIn(expected, new)
        self.assertIn('de  Jetzt', self.section(text, 'BOTH'))
        self.assertIn('en  Untold', self.section(text, 'MISSING'))
        self.assertNotIn('Gleich', text)
        self.assertNotIn('Klang', text)
        words = self.section(self.run_tool('--translations')[1], 'WORDS')
        self.assertIn('old Klang', words)
        self.assertIn('de  Ton', words)

    def test_a_later_commit_can_be_the_start(self):
        self.desktop([['Quit', 'Beenden'], ['Sound', 'Klang'], ['Wake', 'Wecken']])
        self.commit('read')
        self.desktop([['Quit', 'Beenden'], ['Sound', 'Klang'], ['Wake', 'Wecken'], ['Sleep', 'Schlafen']])
        text = self.run_tool('--since', 'read')[1]
        self.assertIn('de  Schlafen', text)
        self.assertNotIn('Wecken', text)


if __name__ == '__main__':
    unittest.main()
