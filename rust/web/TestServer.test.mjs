import assert from 'node:assert/strict';
import { mkdtemp, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createTestServer } from './test-server.mjs';

test('SSR transform cache refreshes after file edits and Vite moduleGraph invalidation', async (t) => {
  // Parallel repository checks must never see this short-lived source file.
  const dir = await mkdtemp(join(await realpath(tmpdir()), 'rubylight-cache-edit-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const ssrCacheRoot = join(dir, 'ssr');
  const modPath = join(dir, 'sample.ts');
  const modUrl = `/@fs/${modPath.replaceAll('\\', '/')}`;

  await writeFile(modPath, 'export const version: number = 1;\n', 'utf8');

  // Server 1 populates the cross-process disk cache for modUrl.
  const firstServer = await createTestServer({ ssrCacheRoot });
  const firstMod = await firstServer.ssrLoadModule(modUrl);
  assert.equal(firstMod.version, 1);

  // Server 2 hits the warm disk cache first, then edits the file on disk and invalidates.
  const warmServer = await createTestServer({ ssrCacheRoot });
  const warmInitial = await warmServer.ssrLoadModule(modUrl);
  assert.equal(warmInitial.version, 1);

  await writeFile(modPath, 'export const version: number = 2;\n', 'utf8');
  warmServer.moduleGraph.invalidateAll();
  const afterInvalidateAll = await warmServer.ssrLoadModule(modUrl);
  assert.equal(afterInvalidateAll.version, 2);

  await writeFile(modPath, 'export const version: number = 3;\n', 'utf8');
  const modId = modPath.replaceAll('\\', '/');
  const graphMod = warmServer.moduleGraph.getModuleById(modId)
    ?? warmServer.moduleGraph.getModuleById(modPath)
    ?? { id: modId, url: modUrl, file: modId };
  warmServer.moduleGraph.invalidateModule(graphMod);
  const afterInvalidateModule = await warmServer.ssrLoadModule(modUrl);
  assert.equal(afterInvalidateModule.version, 3);

  // The source is unchanged but the compiler inputs are stale. A fresh worker must
  // replace the same entry without ever evaluating the old transform.
  const cache = join(ssrCacheRoot, 'default');
  const entries = await readdir(cache);
  assert.equal(entries.length, 1);
  const target = join(cache, entries[0]);
  const saved = JSON.parse(await readFile(target, 'utf8'));
  const epoch = saved.epoch;
  saved.epoch = 'obsolete';
  saved.result.code = 'throw new Error("stale transform")';
  await writeFile(target, JSON.stringify(saved));
  const freshServer = await createTestServer({ ssrCacheRoot });
  assert.equal((await freshServer.ssrLoadModule(modUrl)).version, 3);
  assert.deepEqual(await readdir(cache), entries);
  assert.equal(JSON.parse(await readFile(target, 'utf8')).epoch, epoch);
});
