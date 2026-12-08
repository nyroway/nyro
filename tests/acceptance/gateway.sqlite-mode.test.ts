import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { setTimeout as delay } from "node:timers/promises";

import {
  binary, freePort, mcp, MODEL, PUBLIC_MODEL, raw, request, RESULT, UPSTREAM, VENDOR_KEY,
  waitReady, withFixtureUpstream, withGateway, withTempDir,
} from "./harness.ts";

const clientErrors = Array.from({ length: 100 }, (_, i) => 400 + i);
const generatedClientKey = /^sk-[0-9a-f]{64}$/;
const apiPrefix = "/console/api/v1/";
const openSession = { password_set: false, authenticated: false };
const defaultSettings = { log_retention_days: 7 };

type RequestOptions = NonNullable<Parameters<typeof request>[4]>;

function gatewayRunner(root: string, port: number, env: NodeJS.ProcessEnv = {}) {
  return (label: string, args: readonly string[], run: () => Promise<void>, home = root) =>
    withGateway(root, label, [...args, "--listen", `127.0.0.1:${port}`], async () => {
      await waitReady(port);
      await run();
    }, { ...env, HOME: home, USERPROFILE: home });
}

function gatewayApi(port: number) {
  function admin(method: string, resource: string, value?: unknown, options: RequestOptions & { cookie?: string } = {}) {
    const { cookie, ...settings } = options;
    if (cookie !== undefined) settings.headers = { ...settings.headers, Cookie: cookie };
    return request(port, method, apiPrefix + resource, value, settings);
  }
  const reveal = (id: string, options?: RequestOptions) => admin("POST", "key-secret", { id }, options);
  const models = (key?: string, expect = 200) => request(port, "GET", "/v1/models", undefined, { key, expect });
  return { admin, reveal, models };
}

function assertRedacted(value: unknown, secrets: string[]) {
  const serialized = JSON.stringify(value);
  for (const secret of secrets) {
    assert.ok(!serialized.includes(secret), "response contains a private fixture value");
  }
}

function ids(collection: { id: string }[]) {
  return collection.map(({ id }) => id);
}

function toolNames(response: { result: { tools: { name: string }[] } }) {
  return response.result.tools.map(({ name }) => name);
}

async function checkConsoleRedirect(port: number) {
  for (const method of ["GET", "HEAD"]) {
    const { status, headers, body } = await raw(port, method, "/");
    assert.equal(status, 307, method);
    assert.equal(headers.location, "/console/");
    assert.equal(headers["cache-control"], "no-store");
    assert.equal(body.length, 0);
  }
  assert.equal((await raw(port, "GET", "/", undefined, { Host: "foreign.invalid" })).status, 403);
}

function assetUrls(html: string, tags: RegExp, attribute: RegExp) {
  return Array.from(html.matchAll(tags), ([tag]) => {
    const match = attribute.exec(tag);
    assert.ok(match, `missing asset URL in ${tag}`);
    return match[1];
  });
}

async function checkConsole(port: number) {
  await checkConsoleRedirect(port);
  const page = await raw(port, "GET", "/console/");
  assert.equal(page.status, 200);
  assert.equal(page.headers["content-type"]?.split(";")[0], "text/html");
  const html = page.body.toString();
  const scripts = assetUrls(html, /<script\b(?=[^>]*\btype\s*=\s*["']module["'])[^>]*>/gi, /\bsrc\s*=\s*["']([^"']+)["']/i);
  const styles = assetUrls(html, /<link\b(?=[^>]*\brel\s*=\s*["']stylesheet["'])[^>]*>/gi, /\bhref\s*=\s*["']([^"']+)["']/i);
  assert.ok(scripts.length && styles.length, "console requires a module script and a stylesheet");

  const version = execFileSync(binary, ["--version"], { encoding: "utf8", timeout: 15_000 }).trim().split(/\s+/)[1];
  assert.deepEqual(await request(port, "GET", apiPrefix + "version"), { version });
  for (const url of [...scripts, ...styles]) {
    assert.ok(url.startsWith("/console/assets/"), url);
    const asset = await raw(port, "GET", url);
    assert.equal(asset.status, 200, url);
    assert.ok(asset.body.length, url);
    assert.match(asset.headers["content-type"] ?? "", scripts.includes(url) ? /javascript/ : /text\/css/);
  }
  for (const route of ["models", "models/providers", "keys", "logs", "settings"]) {
    const subpage = await raw(port, "GET", "/console/" + route);
    assert.equal(subpage.status, 200, route);
    assert.equal(subpage.headers["content-type"], "text/html; charset=utf-8");
    assert.deepEqual(subpage.body, page.body);
  }
  for (const path of ["/console/mcps", "/console/assets/missing.js", "/console/unknown"]) {
    assert.equal((await raw(port, "GET", path)).status, 404, path);
  }
  for (const path of ["/console/", "/console/logs", scripts[0]]) {
    assert.equal((await raw(port, "GET", path, undefined, { Host: "foreign.invalid" })).status, 403, path);
  }
  const badFilter = await raw(port, "GET", apiPrefix + "logs?kind=unknown");
  assert.equal(badFilter.status, 400);
  assert.match(badFilter.headers["content-type"] ?? "", /application\/json/);
  assert.equal((await raw(port, "GET", apiPrefix + "provider-catalog/refresh")).status, 405);
}

async function login(port: number, password: string) {
  const response = await raw(port, "POST", apiPrefix + "session", { password }, { "Content-Type": "application/json" });
  assert.equal(response.status, 200);
  assert.deepEqual(JSON.parse(response.body.toString()), { password_set: true, authenticated: true });
  const cookie = response.headers["set-cookie"]?.[0];
  assert.ok(cookie, "login must issue a session cookie");
  for (const attribute of ["HttpOnly", "SameSite=Strict", "Path=/console/api/v1"]) {
    assert.ok(cookie.includes(attribute), attribute);
  }
  assert.equal(response.headers["cache-control"], "no-store");
  return cookie.split(";", 1)[0];
}

test("console password and sessions survive, expire and clear across SQLite restarts", () =>
  withTempDir("sqlite-password", async (root) => {
    const port = await freePort();
    const gateway = gatewayRunner(root, port);
    const { admin, reveal, models } = gatewayApi(port);
    const database = join(root, "console.db");
    const args = ["--database", database];
    const firstPassword = "first-local-password";
    const secondPassword = "second-local-password";
    let client = "";
    let last = "";

    await gateway("password", args, async () => {
      assert.deepEqual(await admin("GET", "session"), openSession);
      client = (await reveal("default")).key;
      await admin("PUT", "password", { new_password: "" }, { expect: 400 });
      await admin("PUT", "password", { new_password: "x".repeat(17000) }, { expect: 413 });
      const writes = await Promise.all(Array.from({ length: 2 }, () =>
        admin("PUT", "password", { new_password: firstPassword }, { expect: [204, 401] })));
      assert.equal(writes.filter((result) => result === null).length, 1);
      assert.ok(writes.some((result) => result?.error?.code === "login_required"));
      assert.deepEqual(await admin("GET", "session"), { password_set: true, authenticated: false });
      await checkConsoleRedirect(port);
      const protectedRoutes = [
        ["GET", "models"], ["GET", "version"], ["GET", "logs/summary"], ["GET", "provider-catalog"],
        ["POST", "provider-catalog/refresh"], ["POST", "key-secret", { id: "default" }],
        ["PUT", "settings", { log_retention_days: 42 }], ["DELETE", "keys/default"],
        ["PUT", "password", { new_password: "ignored" }],
      ] as const;
      for (const [method, resource, body] of protectedRoutes) {
        const result = await admin(method, resource, body, { expect: 401 });
        assert.equal(result.error.code, "login_required", resource);
      }
      await admin("GET", "keys", undefined, { key: client, expect: 401 });
      assert.deepEqual((await models(client)).data, []);
      const denied = await admin("POST", "session", { password: "wrong" }, { expect: 401 });
      assert.equal(denied.error.code, "invalid_credentials");

      const first = await login(port, firstPassword);
      const second = await login(port, firstPassword);
      assert.notEqual(first, second);
      assert.deepEqual(await admin("GET", "keys", undefined, { cookie: first }), [{ id: "default" }]);
      await admin("DELETE", "session", undefined, { cookie: first, expect: 204 });
      await admin("GET", "settings", undefined, { cookie: first, expect: 401 });
      assert.equal((await admin("GET", "session", undefined, { cookie: second })).authenticated, true);
      await admin("PUT", "password", { new_password: "ignored" }, { cookie: second, expect: 403 });
      const wrongPassword = await admin("PUT", "password", {
        new_password: "ignored", current_password: "wrong",
      }, { cookie: second, expect: 403 });
      assert.equal(wrongPassword.error.code, "invalid_current_password");

      const third = await login(port, firstPassword);
      await admin("PUT", "password", {
        new_password: secondPassword, current_password: firstPassword,
      }, { cookie: second, expect: 204 });
      for (const cookie of [second, third]) {
        await admin("GET", "settings", undefined, { cookie, expect: 401 });
      }
      await admin("POST", "session", { password: firstPassword }, { expect: 401 });
      last = await login(port, secondPassword);
      assert.deepEqual(await admin("GET", "settings", undefined, { cookie: last }), defaultSettings);
      await request(port, "GET", "/v1/models", undefined, { headers: { Cookie: last }, expect: 401 });
      await admin("GET", "settings", undefined, {
        cookie: last, headers: { Origin: "http://foreign.invalid" }, expect: 403,
      });
    });

    await gateway("password-restart", args, async () => {
      await admin("GET", "settings", undefined, { cookie: last, expect: 401 });
      const owner = await login(port, secondPassword);
      const other = await login(port, secondPassword);
      const confirmation = { current_password: secondPassword };
      await admin("POST", "password/clear", confirmation, { expect: 401 });
      await admin("POST", "password/clear", {}, { cookie: owner, expect: 422 });
      const wrong = await admin("POST", "password/clear", { current_password: "wrong" }, { cookie: owner, expect: 403 });
      assert.equal(wrong.error.code, "invalid_current_password");
      assert.equal((await admin("GET", "session", undefined, { cookie: owner })).authenticated, true);
      assert.deepEqual(await admin("GET", "settings", undefined, { cookie: other }), defaultSettings);
      await admin("POST", "password/clear", confirmation, { cookie: owner, expect: 204 });
      await admin("POST", "password/clear", confirmation, { cookie: owner, expect: 204 });
      for (const cookie of [undefined, owner, other]) {
        assert.deepEqual(await admin("GET", "session", undefined, { cookie }), openSession);
      }
      assert.deepEqual(await admin("GET", "settings"), defaultSettings);
      await models(undefined, 401);
      assert.deepEqual((await models(client)).data, []);
    });

    await gateway("web-password-cleared", args, async () => {
      assert.deepEqual(await admin("GET", "session"), openSession);
      await admin("PUT", "password", { new_password: "offline-recovery-fixture" }, { expect: 204 });
    });
    execFileSync(binary, ["console", "passwd", "--clear", "--database", database], { timeout: 15_000 });
    await gateway("password-cleared", args, async () => {
      assert.deepEqual(await admin("GET", "session", undefined, { cookie: last }), openSession);
      assert.equal((await reveal("default")).key, client);
    });
  }));

async function withHeldChat<T>(
  upstream: { held: Promise<void>; release(): void },
  start: () => Promise<T>,
  whileHeld: () => Promise<void>,
) {
  const arrived = upstream.held;
  let finished = false;
  const response = start().finally(() => { finished = true; });
  try {
    await Promise.race([
      arrived,
      response.then(() => assert.fail("held chat finished before reaching the upstream")),
      delay(5000, undefined, { ref: false }).then(() => assert.fail("held chat did not reach the upstream")),
    ]);
    await whileHeld();
    assert.equal(finished, false, "original request finished before the upstream released it");
  } finally {
    upstream.release();
    await response;
  }
  return response;
}

function checkDatabase(path: string, defaultKey: string, client: string) {
  const db = new DatabaseSync(path, { readOnly: true });
  try {
    const tables = db.prepare("SELECT name FROM sqlite_schema WHERE type='table'").all();
    const names = new Set(tables.map((row) => row.name));
    names.delete("sqlite_sequence");
    assert.deepEqual(names, new Set(["providers", "models", "mcps", "keys", "logs", "settings"]));
    assert.equal(db.prepare("PRAGMA application_id").get()?.application_id, 0x4f4c5958);
    assert.equal(db.prepare("PRAGMA user_version").get()?.user_version, 5);
    const keys = db.prepare("SELECT id, secret FROM keys").all();
    assert.deepEqual(Object.fromEntries(keys.map(({ id, secret }) => [id, secret])), { default: defaultKey, desktop: client });
  } finally {
    db.close();
  }
}

type LogRow = {
  id: number; kind: string; status: number; outcome: string; tool: string | null;
  usage_state: string | null; total_tokens: number | null;
};

test("SQLite resources, request logs and live changes persist across gateway restarts", () =>
  withTempDir("sqlite-gateway", (root) => withFixtureUpstream(async (upstream) => {
    const port = await freePort();
    const cliKey = "file-and-model-client-marker";
    const gateway = gatewayRunner(root, port, {
      OPENLYNX_SQLITE_FIXTURE: "resolved-incorrectly", OPENLYNX_API_KEY: "quick-mode-test-key",
      OPENLYNX_CLIENT_KEY: cliKey,
    });
    const { admin, reveal, models } = gatewayApi(port);
    const database = join(root, ".openlynx", "openlynx.db");
    const keyFile = join(root, ".openlynx", "client.key");
    const modelPath = "models/" + encodeURIComponent(MODEL);
    const querySecret = "private-query-fixture";
    const oldTarget = "/old/v1/chat/completions";
    const newTarget = "/new/v1/chat/completions";
    const initialTarget = oldTarget + "?token=" + querySecret;
    const url = upstream.url;
    const provider = { id: "openai", api_key: "sqlite-provider-test-key" };
    const model = { id: MODEL, api_base: url + initialTarget, api_key: VENDOR_KEY };
    const service = { id: "files", url: url + "/tools", api_key: UPSTREAM, allowed_tools: ["read"] };
    let defaultKey = "";
    let client = "";
    let history: LogRow[] = [];

    async function chat(key: string, message = "hello", expect = 200) {
      const value = { model: PUBLIC_MODEL, messages: [{ role: "user", content: message }] };
      const response = await request(port, "POST", "/v1/chat/completions", value, { key, expect });
      if (expect === 200) {
        assert.equal(response.model, PUBLIC_MODEL);
        return response.choices[0].message.content as string;
      }
    }

    await gateway("default", [], async () => {
      assert.ok(statSync(database).isFile());
      assert.ok(!existsSync(keyFile));
      await checkConsole(port);
      assert.deepEqual(await admin("GET", "logs"), []);
      assert.deepEqual(await admin("GET", "settings"), defaultSettings);
      assert.deepEqual(await admin("PUT", "settings", { log_retention_days: 14 }), { log_retention_days: 14 });
      for (const invalid of [{ log_retention_days: 0 }, { console_password_hash: "private" }, { provider_catalog: "[]" }]) {
        await admin("PUT", "settings", invalid, { expect: 400 });
      }
      for (const query of ["kind=other", "before=0", "limit=0", "limit=201"]) {
        await admin("GET", "logs?" + query, undefined, { expect: 400 });
      }
      const foreignHeaders: Record<string, string>[] = [
        { Origin: "https://foreign.invalid" }, { Host: "foreign.invalid" }, { Origin: "http://127.0.0.1:1" },
      ];
      for (const headers of foreignHeaders) {
        await admin("GET", "keys", undefined, { headers, expect: clientErrors });
        await reveal("default", { headers, expect: 403 });
        await admin("POST", "provider-catalog/refresh", undefined, { headers, expect: 403 });
      }
      const first = await reveal("default", { headers: { Origin: `http://127.0.0.1:${port}` } });
      assert.equal(first.id, "default");
      assert.match(first.key, generatedClientKey);
      defaultKey = first.key;
      assert.deepEqual(await reveal("default"), first);
      await reveal("unknown", { expect: 404 });
      await admin("GET", "key-secret", undefined, { expect: 405 });
      await admin("POST", "key-secret", { id: "default", all: true }, { expect: 422 });
      await admin("DELETE", "keys/default", undefined, { expect: 409 });
      assert.deepEqual((await models(defaultKey)).data, []);
      for (const invalidKey of [undefined, "wrong-key", VENDOR_KEY, cliKey]) await models(invalidKey, 401);

      assert.deepEqual(await admin("POST", "keys", { id: "desktop" }, { expect: 201 }), { id: "desktop" });
      client = (await reveal("desktop")).key;
      assert.match(client, generatedClientKey);
      assert.notEqual(client, defaultKey);
      await admin("POST", "keys", { id: "desktop" }, { expect: clientErrors });
      assert.deepEqual(await admin("PUT", "keys/desktop", { id: "desktop" }), { id: "desktop" });
      for (const [kind, resource] of [["providers", provider], ["models", model], ["mcps", service]] as const) {
        const view = await admin("POST", kind, resource, { expect: 201 });
        assert.equal(view.id, resource.id);
        assertRedacted(view, [querySecret]);
      }
      for (const [path, kind] of [["/mcp/files", "mcp"], ["/v1/chat/completions", "llm"]]) {
        await request(port, "HEAD", path, undefined, { key: client, expect: 405 });
        const [rejected] = await admin("GET", "logs?kind=" + kind);
        assert.deepEqual([rejected.status, rejected.outcome], [405, "error"], path);
      }
      const resources = [
        ["providers", "providers/openai", ["openai"]], ["models", modelPath, [MODEL]],
        ["mcps", "mcps/files", ["files"]], ["keys", "keys/desktop", ["default", "desktop"]],
      ] as const;
      for (const [kind, path, expected] of resources) {
        const collection = await admin("GET", kind);
        const expectedIds = new Set<string>(expected);
        assert.deepEqual(new Set(ids(collection)), expectedIds);
        const detail = await admin("GET", path);
        assert.ok(expectedIds.has(detail.id));
        if (kind !== "keys") {
          assert.equal(detail.has_api_key, true);
          assert.ok(!Object.hasOwn(detail, "api_key"));
        }
        assertRedacted([collection, detail], [defaultKey, client, provider.api_key, VENDOR_KEY, UPSTREAM, querySecret]);
      }

      assert.deepEqual(ids((await models(client)).data), [PUBLIC_MODEL]);
      await chat("wrong-key", "hello", 401);
      const view = await admin("GET", modelPath);
      assert.equal(view.api_base, url + oldTarget);
      assert.equal(view.has_url_query, true);
      assert.deepEqual(await admin("PUT", modelPath, view), view);
      assert.equal(await chat(client), initialTarget);
      await admin("PUT", modelPath, { id: MODEL, api_base: url + oldTarget + "?version=2" });
      assert.equal(await chat(client), oldTarget + "?version=2");
      await admin("PUT", modelPath, { id: MODEL, api_base: url + oldTarget });
      assert.equal(await chat(client), oldTarget);
      await admin("PUT", "providers/openai", { id: "openai" });
      await mcp(port, undefined, "tools/list", undefined, 401);
      assert.deepEqual(toolNames(await mcp(port, client)), ["read"]);
      await mcp(port, client, "tools/call", "stream", 403);
      await admin("PUT", "mcps/files", { id: "files", url: service.url, allowed_tools: ["read", "stream", "broken"] });
      assert.deepEqual(toolNames(await mcp(port, client)), ["read", "stream", "broken"]);

      const original = await withHeldChat(upstream, () => chat(client, "hold"), async () => {
        await admin("PUT", modelPath, { id: MODEL, api_base: url + newTarget });
        assert.equal(await chat(client), newTarget);
      });
      assert.equal(original, oldTarget);
      const invalid = { id: MODEL, api_base: url + "/unknown-endpoint?token=" + querySecret, api_key: VENDOR_KEY };
      const { error } = await admin("PUT", modelPath, invalid, { expect: clientErrors });
      assert.ok(error.code);
      assert.match(error.message, /api_base|url|endpoint/i);
      assertRedacted(error, [querySecret, VENDOR_KEY]);
      assert.equal((await admin("GET", "models/" + MODEL)).api_base, url + newTarget);
      assert.equal(await chat(client), newTarget);

      const baseline = (await admin("GET", "logs/summary")).requests;
      await chat(client, "private-usage-fixture");
      assert.equal((await mcp(port, client, "tools/call", "broken")).result.isError, true);
      await mcp(port, client, "tools/call", "read");
      history = await admin("GET", "logs");
      assert.equal(history.length, baseline + 3);
      assert.equal(new Set(history.map(({ id }) => id)).size, history.length);
      assert.deepEqual(await admin("GET", `logs?before=${history[0].id}&limit=1`), history.slice(1, 2));
      assert.equal((await admin("GET", "logs/summary?kind=llm")).total_tokens, 6);
      assert.equal((await admin("GET", "logs/summary?kind=mcp")).total_tokens, null);
      const [llm] = await admin("GET", "logs?kind=llm");
      assert.deepEqual([llm.model, llm.protocol, llm.outcome, llm.input_tokens, llm.output_tokens],
        [PUBLIC_MODEL, "openai_chat", "complete", 4, 2]);
      assert.ok(history.some((row) => row.kind === "llm" && row.usage_state === "missing" && row.total_tokens === null));
      const [tool] = await admin("GET", "logs?kind=mcp");
      assert.deepEqual([tool.service, tool.method, tool.tool, tool.outcome], ["files", "tools/call", "read", "complete"]);
      assert.ok(history.some((row) => row.kind === "mcp" && row.tool === "broken" && row.status === 200 && row.outcome === "tool_error"));
      assertRedacted(history, [client, defaultKey, VENDOR_KEY, UPSTREAM, querySecret, "private-usage-fixture", RESULT]);
      const headers = { Origin: "https://foreign.invalid" };
      await admin("GET", "logs", undefined, { headers, expect: 403 });
      await admin("PUT", "settings", { log_retention_days: 1 }, { headers, expect: 403 });
    });

    checkDatabase(database, defaultKey, client);
    const otherHome = join(root, "other-home");
    await mkdir(otherHome);
    await gateway("database-restart", ["--database", database, "--concurrency", "1"], async () => {
      assert.deepEqual(await admin("GET", "settings"), { log_retention_days: 14 });
      assert.deepEqual(await admin("GET", "logs"), history);
      assert.equal((await reveal("default")).key, defaultKey);
      assert.equal((await reveal("desktop")).key, client);
      const held = await withHeldChat(upstream, () => chat(client, "hold"), async () => {
        await chat(client, "hello", 429);
        await mcp(port, client, "tools/list", undefined, 429);
        assert.equal((await admin("GET", "logs/summary")).requests, history.length + 2);
        const rejected: LogRow[] = await admin("GET", "logs?limit=2");
        assert.deepEqual(rejected.map(({ kind, status }) => [kind, status]), [["mcp", 429], ["llm", 429]]);
      });
      assert.equal(held, newTarget);
      assert.equal((await admin("GET", "logs/summary")).requests, history.length + 3);
      assert.equal(await chat(client), newTarget);
      assert.equal(await chat(defaultKey), newTarget);
      assert.deepEqual((await mcp(port, client, "tools/call", "read")).result.structuredContent, [1, 2]);
      assert.deepEqual(toolNames(await mcp(port, client)), ["read", "stream", "broken"]);
      const withoutKey = { ...service, api_key: null, url: url + "/no-token" };
      assert.equal((await admin("PUT", "mcps/files", withoutKey)).has_api_key, false);
      assert.deepEqual((await mcp(port, client, "tools/call", "read")).result.structuredContent, [1, 2]);
      for (const path of ["keys/desktop", modelPath, "mcps/files", "providers/openai"]) {
        await admin("DELETE", path, undefined, { expect: 204 });
        await admin("GET", path, undefined, { expect: 404 });
      }
      await models(client, 401);
      assert.deepEqual((await models(defaultKey)).data, []);
      await mcp(port, defaultKey, "tools/list", undefined, 404);
      await admin("DELETE", "keys/default", undefined, { expect: clientErrors });
    }, otherHome);
    assert.ok(!existsSync(join(otherHome, ".openlynx", "openlynx.db")));

    await gateway("default-restart", ["serve"], async () => {
      assert.equal((await reveal("default")).key, defaultKey);
      await reveal("desktop", { expect: 404 });
      await models(client, 401);
      assert.deepEqual((await models(defaultKey)).data, []);
      for (const kind of ["models", "mcps", "providers"]) assert.deepEqual(await admin("GET", kind), []);
    });

    const config = join(root, "gateway.yaml");
    await writeFile(config, `models: [{id: quick, api_base: ${url}${newTarget}, api_key: quick-mode-test-key}]\n`);
    for (const [label, args] of [
      ["yaml", ["--config", config]], ["quick", ["--model", "quick", "--api-base", url + newTarget]],
    ] as const) {
      await gateway(label, args, async () => {
        for (const path of ["/console/", "/console/logs", "/console/assets/missing.js"]) {
          assert.equal((await raw(port, "GET", path)).status, 404, path);
        }
        for (const resource of ["keys", "logs", "settings", "version", "session"]) {
          await admin("GET", resource, undefined, { expect: 404 });
        }
        await admin("POST", "provider-catalog/refresh", undefined, { expect: 404 });
        await reveal("default", { expect: 404 });
        await models(defaultKey, 401);
        assert.deepEqual(ids((await models(cliKey)).data), ["quick"]);
        assert.ok(!existsSync(keyFile));
      });
    }
  })));

test("renaming and rotating a SQLite client key persist its identity across restarts", () =>
  withTempDir("sqlite-key", async (root) => {
    const port = await freePort();
    const gateway = gatewayRunner(root, port);
    const { admin, reveal, models } = gatewayApi(port);
    const args = ["--database", join(root, "rename.db")];
    const atLimit = "é".repeat(1024);
    const keyPath = "keys/" + encodeURIComponent(atLimit);
    let original = "";

    await gateway("rename-key", args, async () => {
      for (const id of [".", "..", "é".repeat(1025)]) await admin("POST", "keys", { id }, { expect: clientErrors });
      original = (await reveal("default")).key;
      await admin("PUT", "keys/default", { id: atLimit });
      assert.deepEqual(await admin("GET", keyPath), { id: atLimit });
      await reveal("default", { expect: 404 });
      assert.deepEqual(await reveal(atLimit), { id: atLimit, key: original });
    });
    await gateway("rotate-key", args, async () => {
      assert.equal((await reveal(atLimit)).key, original);
      assert.deepEqual(await admin("PUT", keyPath, { id: "editor", rotate: true }), { id: "editor" });
      const replacement = (await reveal("editor")).key;
      assert.match(replacement, generatedClientKey);
      assert.notEqual(replacement, original);
      assert.equal((await reveal("editor")).key, replacement);
      await reveal(atLimit, { expect: 404 });
      await models(original, 401);
      assert.deepEqual((await models(replacement)).data, []);
    });
  }));
