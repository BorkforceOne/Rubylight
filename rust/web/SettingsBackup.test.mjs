import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { hostTexts } from './i18n/host.mjs';
import { LANGUAGES } from './i18n/locale.mjs';
import { languageFile } from './i18n/plugin.mjs';
import { createTestServer } from './test-server.mjs';

const server = await createTestServer();
const { backupFileName, changeLabel, fileProblem, restoreFailure, restoreNote, BACKUP_LIMIT } = await server.ssrLoadModule(
  '/src/components/maintenance/backup.ts',
);
const inspection = secrets => ({
  status: true,
  token: '0'.repeat(32),
  summary: { created_unix: 1_700_000_000, host_version: '4.1.0', secrets, changes: [] },
});

test('a backup file is named by its date and says when it holds secrets', () => {
  const when = new Date(2026, 10, 13, 9, 5, 7);
  assert.equal(backupFileName(false, when), 'rubylight-settings-20261113-090507.zip');
  assert.equal(backupFileName(true, when), 'rubylight-settings-20261113-090507-with-secrets.zip');
});

test('only a non-empty .zip within the host limit is uploaded', () => {
  assert.equal(fileProblem({ name: 'rubylight-settings.zip', size: 1024 }), '');
  assert.equal(fileProblem({ name: 'BACKUP.ZIP', size: 1 }), '');
  assert.match(fileProblem({ name: 'a.zip', size: 0 }), /empty/);
  assert.match(fileProblem({ name: 'a.zip', size: BACKUP_LIMIT + 1 }), /larger/);
  assert.match(fileProblem({ name: 'sunshine.conf', size: 10 }), /\.zip/);
});

test('all host restore warnings keep the translated outcome and recovery outside Details', async t => {
  const { hostText, useLanguage } = await server.ssrLoadModule('/src/lib/i18n.ts');
  t.after(() => useLanguage('en', null));
  const keys = hostTexts().map(({ key }) => key).filter(key => key.startsWith('The settings restore '));
  assert.equal(keys.length, 3);
  const diagnostic = 'C:\\my game\\config: access denied. Try again.\nD:\\second file: busy'.repeat(60);
  for (const language of ['en', ...LANGUAGES]) {
    useLanguage(language, language === 'en' ? null : languageFile(language, keys));
    for (const key of keys) {
      const english = key.replace('{error}', diagnostic);
      const message = hostText(english);
      if (language !== 'en') assert.notEqual(message, english, language);
      const { title, detail } = restoreFailure(message);
      assert.equal(detail, diagnostic, language);
      assert.equal(title, message.replace(diagnostic, '').replace(/\s*[:：]\s*([.。])/, '$1'), language);
      assert.ok(title.includes(key.includes('before-restore') ? 'backups\\before-restore' : 'backups\\restore-failed.zip'), language);
    }
  }
});

test('an unfamiliar restore warning stays intact in Details', () => {
  const message = 'Unrecognized host reply: ' + 'file unavailable. '.repeat(200);
  assert.deepEqual(restoreFailure(message), { title: 'The restore failed', detail: message });
});

test('the restore note warns about a pairing identity only when the backup has one', () => {
  const plain = restoreNote(inspection(false));
  assert.match(plain, /Rubylight 4\.1\.0/);
  assert.match(plain, /saves the current settings first/);
  assert.doesNotMatch(plain, /pairing identity/);
  assert.match(restoreNote(inspection(true)), /pairing identity and sign-in: this PC takes them over/);
  for (const item of ['settings', 'apps', 'covers', 'game_settings', 'devices', 'pairing', 'credentials', 'webhooks', 'assistants']) {
    assert.notEqual(changeLabel(item), item, item);
  }
});

test('secrets are off until chosen, warned about, and confirmed before the download', async () => {
  const panel = await readFile(new URL('./src/components/maintenance/BackupPanel.svelte', import.meta.url), 'utf8');
  assert.match(panel, /let secrets = \$state\(false\);/);
  assert.match(panel, /label="Include pairing identity and sign-in"/);
  assert.match(panel, /\{#if secrets\}\s*<Banner tone="warn">/);
  assert.match(panel, /title: 'Include secrets\?'/);
  assert.doesNotMatch(panel, /Experimental|beta|preview/i);
});

test('the filename uses the same choice as the export across a slow download', async () => {
  const panel = await readFile(new URL('./src/components/maintenance/BackupPanel.svelte', import.meta.url), 'utf8');
  assert.match(panel, /const includeSecrets = secrets;\s*if \(includeSecrets\)/);
  assert.match(panel, /await api.backup.export\(includeSecrets\)[\s\S]*backupFileName\(includeSecrets\)/);
});
