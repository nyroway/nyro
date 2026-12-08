import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { withTempDir } from './harness.ts';

test('an interrupted piped Unix installer leaves the install directory untouched', {
  skip: process.platform === 'win32',
}, async () => {
  const script = await readFile(new URL('../../scripts/install.sh', import.meta.url), 'utf8');
  const lastLine = script.trimEnd().lastIndexOf('\n') + 1;
  await withTempDir('openlynx-install', async dir => {
    const destination = join(dir, 'bin');
    // Keep a regression from making real release downloads.
    await writeFile(join(dir, 'curl'), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
    const result = spawnSync('sh', [], {
      input: script.slice(0, lastLine),
      env: {
        ...process.env, PATH: dir + ':' + process.env.PATH,
        OPENLYNX_INSTALL_DIR: destination, DRY_RUN: '0', VERSION: '2.0.0',
      },
      timeout: 5000,
    });
    assert.ifError(result.error);
    assert.equal(existsSync(destination), false);
  });
});
