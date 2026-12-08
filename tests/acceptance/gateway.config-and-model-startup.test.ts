import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { binary, freePort, gatewayEnvironment, raw, replyJson, request, waitReady, withGateway, withTempDir, withUpstream } from './harness.ts';

const chat = {
  'chat-completions': { path: '/v1/chat/completions' },
  responses: { path: '/v1/responses' }, messages: { path: '/v1/messages' },
  'generate-content': { path: '/v1beta/models/{model}:generateContent', stream: '/v1beta/models/{model}:streamGenerateContent' },
};
const embedding = { embeddings: { path: '/v1/embeddings' } };
const upstreamKey = 'upstream-test-secret';
const yamlKey = 'client-test-secret';
const envKey = 'environment-client-test-key';

async function checkIndex(port: number) {
  const get = await raw(port, 'GET', '/');
  const head = await raw(port, 'HEAD', '/');
  for (const response of [get, head]) {
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], 'application/json');
    assert.equal(response.headers['cache-control'], 'no-store');
    assert.equal(response.headers['content-length'], String(get.body.length));
  }
  assert.equal(head.body.length, 0);
  assert.deepEqual(JSON.parse(get.body.toString()), { origin: `http://127.0.0.1:${port}`, endpoints: { models: '/v1/models', chat } });
  const index = await request(port, 'GET', '/', undefined, { headers: {
    Host: 'gateway.test:8900', 'X-Forwarded-Proto': 'https', 'X-Forwarded-Host': 'other.test',
  } });
  assert.equal(index.origin, 'http://gateway.test:8900');
}

function checkHeadlessKeys(dir: string, args: string[], env: NodeJS.ProcessEnv) {
  for (const value of [undefined, '', 'invalid key marker']) {
    const cli = spawnSync(binary, [...args, '--listen', '127.0.0.1:0'], {
      env: gatewayEnvironment(dir, { ...env, OPENLYNX_CLIENT_KEY: value }), encoding: 'utf8', timeout: 5000,
    });
    assert.ifError(cli.error);
    assert.notEqual(cli.status, null);
    assert.notEqual(cli.status, 0);
    if (value === undefined) {
      assert.match(cli.stderr, /OPENLYNX_CLIENT_KEY/);
      assert.match(cli.stderr, /keys/);
    } else {
      assert.match(cli.stderr, /invalid client key/);
    }
    for (const secret of ['invalid key marker', upstreamKey, 'sk-']) assert.ok(!(cli.stdout + cli.stderr).includes(secret));
  }
}

test('YAML and one-model startup serve the configured model and isolate headless credentials', async () => {
  await withTempDir('openlynx-startup', dir => withUpstream((req, res, body) => {
    assert.equal(req.url, '/v1/chat/completions');
    assert.equal(req.headers.authorization, 'Bearer ' + upstreamKey);
    replyJson(res, { id: 'smoke', object: 'chat.completion', created: 1, model: body.model,
      choices: [{ index: 0, message: { role: 'assistant', content: 'Hello' }, finish_reason: 'stop' }],
      usage: { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3 } });
  }, async url => {
    const path = join(dir, 'gateway.yaml');
    const home = join(dir, 'profile');
    await mkdir(home);
    const endpoint = url + '/v1/chat/completions';
    const env = { HOME: home, USERPROFILE: home, OPENLYNX_API_KEY: upstreamKey,
      OPENLYNX_SMOKE_UPSTREAM_KEY: upstreamKey, OPENLYNX_SMOKE_CLIENT_KEY: yamlKey };
    const background = { ...env, OPENLYNX_CLIENT_KEY: envKey };
    const yamlArgs = ['--config', path];
    const modelArgs = ['--model', 'my-model', '--api-base', endpoint];
    for (const [name, args, model, key] of [
      ['yaml-explicit', ['serve', ...yamlArgs], 'team/my-model', yamlKey],
      ['model-short', modelArgs, 'my-model', envKey],
      ['model-explicit', ['serve', '--model', 'openlynx/my-model', '--api-base', endpoint], 'my-model', envKey],
      ['yaml-short', yamlArgs, 'my-model', envKey],
    ] as const) {
      const yaml = `models:\n  - id: openlynx/${model}\n    api_base: ${endpoint}\n    api_key: env.OPENLYNX_SMOKE_UPSTREAM_KEY\n`
        + (key === yamlKey ? 'keys: [{id: local, key: env.OPENLYNX_SMOKE_CLIENT_KEY}]\n' : 'keys: []\n');
      const isYaml = (args as readonly string[]).includes('--config');
      if (isYaml) await writeFile(path, yaml);
      const port = await freePort();
      await withGateway(dir, name, [...args, '--listen', `127.0.0.1:${port}`], async () => {
        await waitReady(port);
        await checkIndex(port);
        const body = { model, messages: [{ role: 'user', content: 'Hello' }] };
        for (const invalid of [undefined, 'wrong-key', upstreamKey, key === yamlKey ? envKey : yamlKey]) {
          await request(port, 'GET', '/v1/models', undefined, { key: invalid, expect: 401 });
          await request(port, 'POST', '/v1/chat/completions', body, { key: invalid, expect: 401 });
        }
        const models = await request(port, 'GET', '/v1/models', undefined, { key });
        assert.deepEqual(models.data.map((m: {id: string; owned_by: string}) => [m.id, m.owned_by]), [[model, 'OpenLynx']]);
        if (isYaml) await writeFile(path, 'invalid YAML after startup: [');
        assert.equal((await request(port, 'POST', '/v1/chat/completions', body, { key })).model, model);
        await request(port, 'GET', '/console/', undefined, { expect: 404 });
        await request(port, 'GET', '/console/api/v1/models', undefined, { expect: 404 });
      }, background);
      if (isYaml) await writeFile(path, yaml);
      const logs = await readFile(join(dir, name + '.log'), 'utf8');
      for (const value of [envKey, yamlKey, upstreamKey, 'Endpoint index:']) assert.ok(!logs.includes(value));
    }
    for (const [provider, model, variable] of [
      ['deepseek', 'deepseek-flash', 'DEEPSEEK_API_KEY'], ['openai', 'text-embedding-3-small', 'OPENAI_API_KEY'],
      ['anthropic', 'claude-sonnet-4-6', 'ANTHROPIC_API_KEY'], ['google', 'gemini-2.5-flash', 'GOOGLE_API_KEY'],
      ['openrouter', 'openrouter/free', 'OPENROUTER_API_KEY'],
    ]) {
      const port = await freePort();
      await withGateway(dir, provider, ['--model', provider + '/' + model, '--listen', `127.0.0.1:${port}`], async () => {
        await waitReady(port);
        if (provider === 'openrouter') {
          assert.deepEqual((await request(port, 'GET', '/')).endpoints, { models: '/v1/models', chat, embedding });
        }
        const models = await request(port, 'GET', '/v1/models', undefined, { key: envKey });
        assert.deepEqual(models.data.map((m: {id: string; owned_by: string}) => [m.id, m.owned_by]), [[model, 'OpenLynx']]);
      }, { ...background, [variable]: 'catalog-test-key' });
    }
    const data = join(home, '.openlynx');
    assert.ok(!existsSync(data));
    await mkdir(data, { mode: 0o700 });
    await writeFile(join(data, 'client.key'), 'legacy-test-key\n', { mode: 0o600 });
    for (const args of [yamlArgs, modelArgs]) checkHeadlessKeys(home, args, env);
    assert.deepEqual(await readdir(data), ['client.key']);
    assert.equal(await readFile(join(data, 'client.key'), 'utf8'), 'legacy-test-key\n');
  }));
});
