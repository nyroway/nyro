import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { freePort, raw, request, RESULT, REVISION, UPSTREAM, VENDOR_KEY, waitReady, withFixtureUpstream, withGateway, withTempDir } from './harness.ts';

const client = 'mcp-client-sensitive-marker';
type Call = { method?: string; name?: string; server?: string; key?: string | null; cursor?: string; progressToken?: string | number | null };

function rpc(port: number, { method = 'tools/call', name = 'read', server = 'one', key = client, cursor, progressToken = 'smoke-progress' }: Call = {}) {
  const headers: Record<string, string> = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream',
    'MCP-Protocol-Version': REVISION, 'Mcp-Method': method };
  if (key !== null) headers.Authorization = 'Bearer ' + key;
  if (method === 'tools/call') headers['Mcp-Name'] = name;
  const meta = { 'io.modelcontextprotocol/protocolVersion': REVISION, 'io.modelcontextprotocol/clientCapabilities': {},
    'io.modelcontextprotocol/clientInfo': { name: 'openlynx-smoke', version: '1' }, progressToken: progressToken ?? undefined };
  const params = { _meta: meta, ...(method === 'tools/call' ? { name, arguments: { query: 'smoke' } } : {}), cursor };
  return raw(port, 'POST', '/mcp/' + server, { jsonrpc: '2.0', id: 7, method, params }, headers);
}

test('MCP discovery, tool authorization and progress share a gateway with LLM requests', async () => {
  await withTempDir('openlynx-mcp', dir => withFixtureUpstream(async upstream => {
    const config = join(dir, 'personal.yaml');
    const port = await freePort();
    const args = ['--config', config, '--listen', `127.0.0.1:${port}`];
    const envKey = 'mcp-environment-client-marker';
    const env = { TEST_MCP_TOKEN: UPSTREAM, OPENLYNX_CLIENT_KEY: envKey, TEST_LLM_KEY: VENDOR_KEY, RUST_LOG: 'debug,rmcp=trace' };
    const mcps = `mcps:
  - id: one
    url: ${upstream.url}/one
    api_key: env.TEST_MCP_TOKEN
    allowed_tools: [read]
  - id: two
    url: ${upstream.url}/no-token
    allowed_tools: [read, stream]
`;
    await writeFile(config, mcps);
    await withGateway(dir, 'environment-key', args, async () => {
      await waitReady(port);
      assert.deepEqual((await request(port, 'GET', '/')).endpoints, { mcp: '/mcp/{id}' });
      assert.equal((await rpc(port, { key: envKey })).status, 200);
      assert.equal((await rpc(port, { key: null })).status, 401);
      assert.deepEqual((await request(port, 'GET', '/v1/models', undefined, { key: envKey })).data, []);
    }, env);
    await writeFile(config, mcps + `models:
  - id: public
    api_base: ${upstream.url}/v1/chat/completions
    api_key: env.TEST_LLM_KEY
keys: [{id: client, key: ${client}}]
`);
    await withGateway(dir, 'explicit-key', args, async () => {
      await waitReady(port);
      const prompt = { model: 'public', messages: [{ role: 'user', content: 'hello' }] };
      const chat = await request(port, 'POST', '/v1/chat/completions', prompt, { key: client });
      assert.equal(chat.choices[0].message.content, '/v1/chat/completions');
      for (const key of [envKey, UPSTREAM]) {
        await request(port, 'POST', '/v1/chat/completions', prompt, { key, expect: 401 });
        assert.equal((await rpc(port, { key })).status, 401);
      }
      for (const [server, allowed] of Object.entries({ one: ['read'], two: ['read', 'stream'] })) {
        const list = await rpc(port, { method: 'tools/list', server, cursor: 'next-page' });
        assert.equal(list.status, 200);
        assert.deepEqual(JSON.parse(list.body.toString()).result.tools.map((tool: {name: string}) => tool.name), allowed);
        const call = await rpc(port, { server });
        assert.equal(call.status, 200);
        assert.deepEqual(JSON.parse(call.body.toString()).result.structuredContent, [1, 2]);
      }
      const before = upstream.calls.slice();
      assert.equal((await rpc(port, { server: 'one', name: 'stream' })).status, 403);
      assert.equal((await rpc(port, { server: 'two', name: 'hidden' })).status, 403);
      assert.equal((await rpc(port, { server: 'missing' })).status, 404);
      assert.deepEqual(upstream.calls, before);
      for (const [method, progressToken] of [['tools/call', 'client-call'], ['tools/list', 37], ['tools/call', null]] as const) {
        const reply = await rpc(port, { method, progressToken, server: 'two', name: 'stream', cursor: method === 'tools/list' ? 'progress-page' : undefined });
        assert.equal(reply.status, 200);
        const body = reply.body.toString();
        const events = reply.headers['content-type']?.includes('text/event-stream')
          ? body.split(/\r?\n/).filter(line => line.startsWith('data: ')).map(line => JSON.parse(line.slice(6))) : [JSON.parse(body)];
        assert.equal(events.at(-1).id, 7);
        assert.ok('result' in events.at(-1));
        assert.deepEqual(events.slice(0, -1).map(event => [event.method, event.params.progressToken, event.params.progress]),
          progressToken === null ? [] : [['notifications/progress', progressToken, 1], ['notifications/progress', progressToken, 2]]);
      }
    }, env);
    assert.ok(!existsSync(join(dir, '.openlynx')));
    for (const name of (await readdir(dir)).filter(name => name.endsWith('.log'))) {
      const output = await readFile(join(dir, name), 'utf8');
      for (const secret of [client, envKey, UPSTREAM, RESULT]) assert.ok(!output.includes(secret));
    }
  }));
});
