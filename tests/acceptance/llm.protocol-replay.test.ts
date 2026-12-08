import assert from 'node:assert/strict';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { freePort, raw, waitReady, withGateway, withTempDir, withUpstream } from './harness.ts';

const fixtureDir = fileURLToPath(new URL('../fixtures/', import.meta.url));
const clientKey = 'replay-client-key';
const upstreamKey = 'replay-upstream-key';
const protocols = ['openai-chat', 'openai-responses', 'anthropic-messages', 'google-content'] as const;
type Protocol = typeof protocols[number];

// Recordings contain complete vendor payloads, including vendor-specific extension fields.
type Payload = Record<string, any>;
type Recording = {
  replay_model: string;
  protocol: Protocol;
  request: { path: string; body_json: Payload };
  response: { status: number; headers: Record<string, string>; body_base64: string };
};
type Reply = { path: string; mime: string; body: Buffer };
type Call = { model: string; body: Payload };
type Frame = { event: string; data: any };

function endpoint(wire: Protocol, model: string, stream: boolean) {
  switch (wire) {
    case 'google-content':
      return `/v1beta/models/${model}:${stream ? 'streamGenerateContent?alt=sse' : 'generateContent'}`;
    case 'anthropic-messages': return '/v1/messages';
    case 'openai-responses': return '/v1/responses';
    case 'openai-chat': return '/v1/chat/completions';
  }
}

function frames(body: Buffer): Frame[] {
  const events: Frame[] = [];
  for (const frame of body.toString().replaceAll('\r\n', '\n').split('\n\n')) {
    const lines = frame.split(/[\r\n]/);
    const data = lines.filter(line => line.startsWith('data:'))
      .map(line => line.slice(5).replace(/^ /, '')).join('\n');
    if (!data) continue;
    const event = lines.find(line => line.startsWith('event:'))?.slice(6).trim() ?? 'message';
    events.push({ event, data: data === '[DONE]' ? data : JSON.parse(data) });
  }
  return events;
}

function matrixModel(wire: Protocol, stream: boolean) {
  return `${wire}-${stream ? 'stream' : 'json'}`;
}

async function loadFixtures() {
  const replies = new Map<string, Reply>();
  const recordings = new Map<string, Recording>();
  for (const tree of ['protocol', 'cassettes']) {
    const dir = join(fixtureDir, tree);
    const paths = (await readdir(dir, { recursive: true })).filter(path => path.endsWith('.jsonl')).sort();
    for (const path of paths) {
      const contents = await readFile(join(dir, path), 'utf8');
      for (const line of contents.trimEnd().split(/\r?\n/)) {
        const item: Recording = JSON.parse(line);
        const { replay_model: model, request, response } = item;
        assert.ok(!recordings.has(model), `duplicate model ${model} in ${path}`);
        assert.equal(response.status, 200, path);
        recordings.set(model, item);
        const upstreamPath = request.path.includes(':streamGenerateContent')
          ? request.path.split('?')[0] + '?alt=sse' : request.path;
        replies.set(model, {
          path: upstreamPath, mime: response.headers['content-type'], body: Buffer.from(response.body_base64, 'base64'),
        });
      }
    }
  }
  assert.ok(recordings.size >= 37, `found ${recordings.size} native recordings`);
  assert.deepEqual(new Set(Array.from(recordings.values(), record => record.protocol)), new Set(protocols));
  for (const wire of protocols) {
    for (const stream of [false, true]) {
      replies.set(matrixModel(wire, stream), {
        path: endpoint(wire, 'fixture', stream),
        mime: stream ? 'text/event-stream' : 'application/json',
        body: await readFile(join(fixtureDir, 'protocol-matrix', wire + (stream ? '.sse' : '.json'))),
      });
    }
  }
  return { replies, recordings };
}

async function call(port: number, wire: Protocol, model: string, body: Payload, stream: boolean) {
  const headers: Record<string, string> = { 'Content-Type': 'application/json' };
  if (wire === 'anthropic-messages') {
    headers['x-api-key'] = clientKey;
    headers['anthropic-version'] = '2023-06-01';
  } else if (wire === 'google-content') {
    headers['x-goog-api-key'] = clientKey;
  } else {
    headers.Authorization = 'Bearer ' + clientKey;
  }
  const response = await raw(port, 'POST', endpoint(wire, model, stream), body, headers);
  assert.equal(response.status, 200, `${wire} to ${model}: ${response.body.subarray(0, 500)}`);
  assert.match(response.headers['content-type'] ?? '', stream ? /text\/event-stream/ : /application\/json/, model);
  return stream ? frames(response.body) : JSON.parse(response.body.toString());
}

async function replayNative(port: number, record: Recording, reply: Reply, calls: Call[]) {
  const { replay_model: alias, protocol: wire } = record;
  const stream = reply.mime.includes('text/event-stream');
  const payload = structuredClone(record.request.body_json);
  if (wire !== 'google-content') payload.model = alias;
  if (wire === 'openai-chat' && stream) {
    payload.stream_options ??= {};
    payload.stream_options.include_usage = true;
  }
  const before = calls.length;
  const actual = await call(port, wire, alias, payload, stream);
  const expectedRequest = wire === 'openai-responses' ? { ...payload, store: false } : payload;
  assert.deepEqual(calls.slice(before), [{ model: alias, body: expectedRequest }], `outbound request for ${alias}`);

  const expected = stream ? frames(reply.body) : JSON.parse(reply.body.toString());
  for (const body of stream ? expected.map((frame: Frame) => frame.data) : [expected]) {
    if (body === null || typeof body !== 'object' || Array.isArray(body)) continue;
    let message = body;
    if (stream && wire === 'anthropic-messages') message = body.message ?? {};
    if (stream && wire === 'openai-responses') message = body.response ?? {};
    if (Object.hasOwn(message, 'model')) message.model = alias;
  }
  assert.deepEqual(actual, expected, `native response for ${alias}`);
}

function crossRequest(wire: Protocol, model: string, stream: boolean) {
  if (wire === 'google-content') {
    return { contents: [{ role: 'user', parts: [{ text: 'Hello' }] }], generationConfig: { maxOutputTokens: 32 } };
  }
  if (wire === 'openai-responses') return { model, input: 'Hello', max_output_tokens: 32, stream };
  return { model, messages: [{ role: 'user', content: 'Hello' }], max_tokens: 32, stream };
}

function joinText(parts: unknown[]) {
  for (const text of parts) assert.equal(typeof text, 'string', 'expected a text fragment');
  return parts.join('');
}

function messageText(message: string | Payload[]) {
  return typeof message === 'string' ? message : joinText(message.map(part => part.text));
}

function checkForwarded(wire: Protocol, body: Payload) {
  let message;
  let limit;
  if (wire === 'google-content') {
    message = body.contents[0].parts;
    limit = body.generationConfig.maxOutputTokens;
  } else if (wire === 'openai-responses') {
    message = typeof body.input === 'string' ? body.input : body.input[0].content;
    limit = body.max_output_tokens;
  } else {
    message = body.messages[0].content;
    limit = body.max_tokens;
  }
  assert.deepEqual([messageText(message), limit], ['Hello', 32]);
}

function streamText(wire: Protocol, events: Frame[]) {
  const values = events.map(frame => frame.data);
  const last = values.at(-1);
  switch (wire) {
    case 'openai-chat':
      assert.equal(last, '[DONE]');
      return joinText(values.slice(0, -1).flatMap(event =>
        event.choices.map((choice: Payload) => choice.delta.content || '')));
    case 'anthropic-messages':
      assert.equal(last.type, 'message_stop');
      return joinText(values.filter(event => event.delta?.type === 'text_delta').map(event => event.delta.text));
    case 'google-content':
      assert.equal(last.candidates[0].finishReason, 'STOP');
      return joinText(values.flatMap(event => (event.candidates ?? []).flatMap((candidate: Payload) =>
        (candidate.content?.parts ?? []).map((part: Payload) => part.text))));
    case 'openai-responses':
      assert.equal(last.type, 'response.completed');
      return joinText(values.filter(event => event.type === 'response.output_text.delta').map(event => event.delta));
  }
}

function jsonText(wire: Protocol, body: Payload) {
  switch (wire) {
    case 'openai-chat': return messageText(body.choices[0].message.content);
    case 'anthropic-messages': return body.content[0].text;
    case 'google-content': return body.candidates[0].content.parts[0].text;
    case 'openai-responses': return body.output[0].content[0].text;
  }
}

test('replay native exchanges and convert all client and upstream protocol pairs', async t => {
  const { replies, recordings } = await loadFixtures();
  const calls: Call[] = [];
  await withTempDir('openlynx-replay', root => withUpstream((req, res, body) => {
    const model = req.url!.split('/')[1];
    const reply = replies.get(model);
    assert.ok(reply, `unknown replay model ${model}`);
    assert.equal(req.url, '/' + model + reply.path);
    if (reply.path.includes(':generateContent') || reply.path.includes(':streamGenerateContent')) {
      assert.equal(req.headers['x-goog-api-key'], upstreamKey);
    } else if (reply.path.endsWith('/messages')) {
      assert.equal(req.headers['x-api-key'], upstreamKey);
    } else {
      assert.equal(req.headers.authorization, 'Bearer ' + upstreamKey);
    }
    calls.push({ model, body });
    res.writeHead(200, { 'Content-Type': reply.mime }).end(reply.body);
  }, async url => {
    const models = Array.from(replies, ([id, reply]) => ({
      id, api_base: url + '/' + id + reply.path.replace(':streamGenerateContent?alt=sse', ':generateContent'), api_key: upstreamKey,
    }));
    const config = join(root, 'gateway.yaml');
    await writeFile(config, JSON.stringify({ models, keys: [{ id: 'replay', key: clientKey }] }));
    const port = await freePort();
    await withGateway(root, 'replay', ['--config', config, '--listen', `127.0.0.1:${port}`], async () => {
      await waitReady(port);
      for (const [alias, record] of recordings) {
        await t.test('native ' + alias, () => replayNative(port, record, replies.get(alias)!, calls));
      }
      for (const target of protocols) {
        for (const stream of [false, true]) {
          const model = matrixModel(target, stream);
          for (const source of protocols) {
            await t.test(`${source} to ${model}`, async () => {
              const before = calls.length;
              const result = await call(port, source, model, crossRequest(source, model, stream), stream);
              const forwarded = calls.slice(before);
              assert.equal(forwarded.length, 1);
              assert.equal(forwarded[0].model, model);
              checkForwarded(target, forwarded[0].body);
              assert.equal(stream ? streamText(source, result) : jsonText(source, result), 'OpenLynx replay');
            });
          }
        }
      }
    });
  }));
});
