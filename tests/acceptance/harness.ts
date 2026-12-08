import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, open, readFile, rm } from 'node:fs/promises';
import http, { type IncomingMessage, type OutgoingHttpHeaders, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const repository = fileURLToPath(new URL('../../', import.meta.url));
const debugBinary = process.platform === 'win32' ? 'target/debug/openlynx.exe' : 'target/debug/openlynx';
export const binary = resolve(repository, process.env.OPENLYNX_BINARY ?? debugBinary);
export const UPSTREAM = 'mcp-upstream-sensitive-marker';
export const RESULT = 'mcp-tool-result-sensitive-marker';
export const REVISION = '2026-07-28';
export const MODEL = 'openlynx/team/assistant';
export const PUBLIC_MODEL = 'team/assistant';
export const VENDOR_KEY = 'env.OPENLYNX_SQLITE_FIXTURE';

export function gatewayEnvironment(dir: string, overrides: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) =>
    !name.startsWith('OPENLYNX_') && name !== 'RUST_LOG'));
  return { ...env, HOME: dir, USERPROFILE: dir, ...overrides };
}

export async function withTempDir<T>(name: string, run: (dir: string) => Promise<T>): Promise<T> {
  const dir = await mkdtemp(join(tmpdir(), name + '-'));
  try {
    return await run(dir);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

export async function withGateway<T>(dir: string, name: string, args: string[], run: () => Promise<T>, env: NodeJS.ProcessEnv = {}): Promise<T> {
  const path = join(dir, name + '.log');
  const log = await open(path, 'w');
  try {
    const child = spawn(binary, args, { env: gatewayEnvironment(dir, env), stdio: ['ignore', log.fd, log.fd] });
    const closed = new Promise<void>(done => child.once('close', () => done()));
    await once(child, 'spawn');
    try {
      return await run();
    } finally {
      const running = child.exitCode === null && child.signalCode === null;
      if (running) {
        child.kill('SIGTERM');
      }
      let timedOut = false;
      const timeout = setTimeout(() => { timedOut = true; child.kill('SIGKILL'); }, 12_000);
      try {
        await closed;
        if (!running || timedOut || (process.platform !== 'win32' && child.exitCode !== 0)) {
          throw new Error(`${name} exited ${child.exitCode ?? child.signalCode}: ${await readFile(path, 'utf8')}`);
        }
      } finally {
        clearTimeout(timeout);
      }
    }
  } finally {
    await log.close();
  }
}

export async function freePort(): Promise<number> {
  const server = http.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = (server.address() as AddressInfo).port;
  await new Promise<void>((done, fail) => server.close(err => err ? fail(err) : done()));
  return port;
}

async function readBody(message: IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const chunk of message) chunks.push(chunk);
  return Buffer.concat(chunks);
}

export async function raw(port: number, method: string, path: string, value?: unknown, headers: OutgoingHttpHeaders = {}) {
  const response = await new Promise<IncomingMessage>((done, fail) => {
    const req = http.request({ hostname: '127.0.0.1', port, method, path, headers, signal: AbortSignal.timeout(8000) }, done);
    req.on('error', fail);
    req.end(value === undefined ? undefined : JSON.stringify(value));
  });
  return { status: response.statusCode!, headers: response.headers, body: await readBody(response) };
}

export async function waitReady(port: number) {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    try {
      if ((await raw(port, 'GET', '/readyz')).status === 200) return;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ECONNREFUSED') throw error;
    }
    await delay(30);
  }
  throw new Error(`gateway on port ${port} did not become ready`);
}

interface RequestOptions {
  key?: string;
  headers?: OutgoingHttpHeaders;
  expect?: number | number[];
}

export async function request(port: number, method: string, path: string, value?: unknown, options: RequestOptions = {}) {
  const headers: OutgoingHttpHeaders = { 'Content-Type': 'application/json', ...options.headers };
  if (options.key !== undefined) headers.Authorization = 'Bearer ' + options.key;
  const { status, headers: reply, body } = await raw(port, method, path, value, headers);
  const expected = options.expect ?? 200;
  assert.ok((Array.isArray(expected) ? expected : [expected]).includes(status), `${method} ${path} returned ${status}, expected ${expected}`);
  return body.length && reply['content-type']?.includes('application/json') ? JSON.parse(body.toString()) : null;
}

export function mcp(port: number, key: string | undefined, method = 'tools/list', name?: string, expect: number | number[] = 200) {
  const meta = { 'io.modelcontextprotocol/protocolVersion': REVISION,
    'io.modelcontextprotocol/clientInfo': { name: 'sqlite-smoke', version: '1' }, 'io.modelcontextprotocol/clientCapabilities': {} };
  const headers: OutgoingHttpHeaders = { Accept: 'application/json, text/event-stream', 'Mcp-Method': method, 'MCP-Protocol-Version': REVISION };
  const params = method === 'tools/list' ? { _meta: meta, cursor: 'next-page' } : { _meta: meta, name, arguments: {} };
  if (name) headers['Mcp-Name'] = name;
  return request(port, 'POST', '/mcp/files', { jsonrpc: '2.0', id: 1, method, params }, { key, headers, expect });
}

type Handler = (req: IncomingMessage, res: ServerResponse, body: any) => void | Promise<void>;

export async function withUpstream<T>(handle: Handler, run: (url: string) => Promise<T>) {
  let failure: Error | undefined;
  const server = http.createServer(async (req, res) => {
    try {
      assert.equal(req.method, 'POST');
      await handle(req, res, JSON.parse((await readBody(req)).toString()));
    } catch (error) {
      failure ??= error instanceof Error ? error : new Error(String(error));
      res.destroy();
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  try {
    return await run(`http://127.0.0.1:${(server.address() as AddressInfo).port}`);
  } finally {
    const closing = new Promise<void>((done, fail) => server.close(err => err ? fail(err) : done()));
    server.closeAllConnections();
    await closing;
    if (failure) throw failure;
  }
}

export function replyJson(res: ServerResponse, body: unknown) {
  res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(body));
}

interface FixtureUpstream {
  url: string;
  calls: [string, string][];
  held: Promise<void>;
  release(): void;
}

export async function withFixtureUpstream<T>(run: (upstream: FixtureUpstream) => Promise<T>) {
  const calls: [string, string][] = [];
  let arrived = Promise.withResolvers<void>();
  let released = Promise.withResolvers<void>();
  return withUpstream(async (req, res, body) => {
    const path = req.url!;
    if (path.split('?')[0].endsWith('/v1/chat/completions')) {
      if (req.headers.authorization !== 'Bearer ' + VENDOR_KEY) {
        res.writeHead(401).end();
        return;
      }
      const message = body.messages[0].content;
      if (message === 'hold') {
        const gate = released;
        const timeout = setTimeout(() => gate.reject(new Error('held upstream request was never released')), 8000);
        arrived.resolve();
        try {
          await gate.promise;
        } finally {
          clearTimeout(timeout);
        }
      }
      const usage = message === 'private-usage-fixture' ? { prompt_tokens: 4, completion_tokens: 2, total_tokens: 6 }
        : message === 'zero-usage-fixture' ? { prompt_tokens: 0, completion_tokens: 0, total_tokens: 0 } : undefined;
      replyJson(res, { id: 'chat', object: 'chat.completion', created: 1, model: body.model,
        choices: [{ index: 0, message: { role: 'assistant', content: path }, finish_reason: 'stop' }], usage });
      return;
    }
    assert.equal(req.headers.authorization, path === '/no-token' ? undefined : 'Bearer ' + UPSTREAM);
    assert.equal(req.headers['mcp-protocol-version'], REVISION);
    assert.equal(req.headers['mcp-method'], body.method);
    const { params, method, id } = body;
    assert.equal(params._meta['io.modelcontextprotocol/clientInfo'].name, 'openlynx');
    let result: unknown;
    switch (method) {
      case 'server/discover':
        result = { resultType: 'complete', supportedVersions: [REVISION], capabilities: { tools: {} }, ttlMs: 0, cacheScope: 'private' };
        break;
      case 'tools/list': {
        const names = params.cursor ? ['read', 'stream', 'drop', 'broken'] : ['hidden'];
        result = { tools: names.map(name => ({ name, inputSchema: { type: 'object' } })), nextCursor: params.cursor ? undefined : 'next-page' };
        break;
      }
      case 'tools/call':
        calls.push([path, params.name]);
        if (params.name === 'drop') {
          res.destroy();
          return;
        }
        result = { resultType: 'complete', content: [{ type: 'text', text: RESULT }], structuredContent: [1, 2],
          isError: params.name === 'broken' ? true : undefined };
        break;
      default: throw new Error('unexpected MCP method ' + method);
    }
    const response = { jsonrpc: '2.0', id, result };
    if (params.name !== 'stream' && params.cursor !== 'progress-page') {
      replyJson(res, response);
      return;
    }
    const tokens = ['unrelated-upstream-token', params._meta.progressToken, params._meta.progressToken];
    const progress = tokens.map((progressToken, index) => ({ jsonrpc: '2.0', method: 'notifications/progress',
      params: { progressToken, progress: index, total: 2 } }));
    const frames = Buffer.from([...progress, response].map(event => 'data: ' + JSON.stringify(event) + '\n\n').join(''));
    res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Content-Length': frames.length });
    for (let i = 0; i < frames.length; i += 7) {
      res.write(frames.subarray(i, i + 7));
      await new Promise<void>(done => setImmediate(done));
    }
    res.end();
  }, url => run({ url, calls, get held() { return arrived.promise; }, release() {
    released.resolve();
    arrived = Promise.withResolvers<void>();
    released = Promise.withResolvers<void>();
  } }));
}
