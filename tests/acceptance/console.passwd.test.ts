import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { binary, freePort, gatewayEnvironment, request, waitReady, withGateway, withTempDir } from './harness.ts';

const session = '/console/api/v1/session';
const password = '/console/api/v1/password';

test('console passwd clears an idle database, respects database selection and rejects unsafe arguments', async () => {
  await withTempDir('openlynx-passwd', async dir => {
    function cli(args: string[], env: NodeJS.ProcessEnv = {}) {
      const result = spawnSync(binary, ['console', ...args], { env: gatewayEnvironment(dir, env), encoding: 'utf8', timeout: 15_000 });
      assert.ifError(result.error);
      assert.notEqual(result.status, null);
      return result;
    }
    const help = cli([]);
    assert.equal(help.status, 0);
    assert.match(help.stdout, /passwd/);
    const marker = 'accidental-plaintext-marker';
    for (const arg of [marker, '--clear=' + marker]) {
      const rejected = cli(['passwd', arg]);
      assert.notEqual(rejected.status, 0);
      assert.ok(!(rejected.stdout + rejected.stderr).includes(marker));
      assert.match(rejected.stderr, /terminal prompt/);
    }

    const defaultDb = join(dir, '.openlynx', 'openlynx.db');
    const customDb = join(dir, 'custom.db');
    const custom = { OPENLYNX_DATABASE: customDb };
    const port = await freePort();
    const args = ['--listen', `127.0.0.1:${port}`];
    for (const [name, db, env] of [['default', defaultDb, {}], ['custom', customDb, custom]] as const) {
      await withGateway(dir, name, args, async () => {
        await waitReady(port);
        await request(port, 'PUT', password, { new_password: 'offline-recovery-fixture' }, { expect: 204 });
        const busy = cli(['passwd', '--clear'], env);
        assert.notEqual(busy.status, 0);
        assert.match(busy.stderr, /stop/i);
        if (name === 'custom') {
          const explicit = cli(['passwd', '--database', defaultDb, '--clear'], env);
          assert.equal(explicit.status, 0, explicit.stderr);
        }
      }, env);
      assert.ok(existsSync(db));
      const flags = name === 'custom' ? ['--database', customDb] : [];
      const result = cli(['passwd', ...flags, '--clear']);
      assert.equal(result.status, 0, result.stderr);
      await withGateway(dir, name + '-cleared', args, async () => {
        await waitReady(port);
        assert.deepEqual(await request(port, 'GET', session), { password_set: false, authenticated: false });
      }, env);
    }
    const missing = join(dir, 'missing.db');
    assert.notEqual(cli(['passwd', '--database', missing, '--clear']).status, 0);
    assert.ok(!existsSync(missing));
    const empty = join(dir, 'empty-home');
    await mkdir(empty);
    assert.notEqual(cli(['passwd', '--clear'], { HOME: empty, USERPROFILE: empty }).status, 0);
    assert.ok(!existsSync(join(empty, '.openlynx')));
  });
});
