import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test, type Browser, type BrowserContext, type Page, type Route } from "@playwright/test";
import {
  binary, freePort, mcp, MODEL, PUBLIC_MODEL, replyJson, request, UPSTREAM, VENDOR_KEY,
  waitReady, withFixtureUpstream, withGateway, withTempDir, withUpstream,
} from "../harness.ts";

declare global {
  interface Window {
    copiedText: string;
    denyCopy?: boolean;
    deferCopy?: boolean;
    rejectCopy?: (error: Error) => void;
  }
}

async function consolePage(profile: Browser | BrowserContext) {
  const page = await profile.newPage();
  // Clipboard writes stay inside this page, including when a fixture key is revealed.
  await page.addInitScript(() => {
    window.copiedText = "";
    Object.defineProperty(navigator, "clipboard", { value: {
      async write(items: ClipboardItem[]) {
        if (window.denyCopy) throw new Error("clipboard denied");
        const text = await (await items[0].getType("text/plain")).text();
        if (window.deferCopy) {
          await new Promise<never>((_, reject) => { window.rejectCopy = reject; });
        }
        window.copiedText = text;
      },
      async writeText(text: string) {
        if (window.denyCopy) throw new Error("clipboard denied");
        window.copiedText = text;
      },
    } });
  });
  return page;
}

async function withConsole<T>(
  directory: string, name: string, database: string,
  run: (port: number, origin: string) => Promise<T>,
) {
  const port = await freePort();
  const address = `127.0.0.1:${port}`;
  return withGateway(directory, name, ["--database", database, "--listen", address], async () => {
    await waitReady(port);
    return run(port, `http://${address}`);
  });
}

function keyRow(page: Page, id: string) {
  return page.getByRole("row").filter({ has: page.getByRole("button", { name: id, exact: true }) });
}

async function copyKey(page: Page, id: string) {
  const row = keyRow(page, id);
  const [response] = await Promise.all([
    page.waitForResponse(response => response.url().endsWith("/console/api/v1/key-secret")),
    row.getByRole("button", { name: /^(Copy key|Copied)$/ }).click(),
  ]);
  expect(await response.headerValue("cache-control")).toBe("no-store");
  await expect(row.getByRole("button", { name: "Copied", exact: true })).toBeVisible();
  const key = await page.evaluate(() => window.copiedText);
  expect(key).toBeTruthy();
  expect(await page.locator("body").innerText()).not.toContain(key);
  return key;
}

async function manageClientKeys(page: Page, port: number) {
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  const existingId = "editor with spaces ";
  await request(port, "POST", "/console/api/v1/keys", { id: existingId, key: "fixture-preserve-id" }, { expect: 201 });
  await nav.getByRole("link", { name: "Keys" }).click();
  await page.getByRole("button", { name: existingId.trim(), exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  expect(await request(port, "GET", "/console/api/v1/keys")).toContainEqual({ id: existingId });
  expect(await copyKey(page, existingId.trim())).toBe("fixture-preserve-id");

  await page.getByRole("button", { name: "Create key" }).click();
  await dialog.getByLabel("Key ID").fill("editor");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  const editorKey = await copyKey(page, "editor");
  await request(port, "GET", "/v1/models", undefined, { key: editorKey });
  await page.getByRole("button", { name: "editor", exact: true }).click();
  await dialog.getByRole("button", { name: "Rotate key" }).click();
  await dialog.getByRole("button", { name: "Rotate key" }).click();
  await expect(dialog).toHaveCount(0);
  const replacement = await copyKey(page, "editor");
  expect(replacement).not.toBe(editorKey);
  await request(port, "GET", "/v1/models", undefined, { key: editorKey, expect: 401 });
  await request(port, "GET", "/v1/models", undefined, { key: replacement });

  await page.getByRole("button", { name: "editor", exact: true }).click();
  await dialog.getByRole("button", { name: "Delete" }).click();
  await dialog.getByRole("button", { name: "Delete" }).click();
  await expect(page.getByRole("button", { name: "editor", exact: true })).toHaveCount(0);
  await request(port, "GET", "/v1/models", undefined, { key: replacement, expect: 401 });
  await nav.getByRole("link", { name: "Logs" }).click();
}

function pickNonGoogleProviders<T extends { id: string; name: string }>(catalog: T[]): [T, T] {
  const candidates = catalog.filter(p => p.id !== "google");
  const primary = candidates[0] ?? catalog[0];
  const secondary = candidates[1] ?? catalog.find(p => p.id !== primary.id)!;
  return [primary, secondary];
}

async function configureLlm(page: Page, port: number, upstream: string) {
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  const reads: unknown[] = [];
  page.on("request", req => {
    if (req.url().endsWith("/key-secret")) reads.push(req.postDataJSON());
  });
  await nav.getByRole("link", { name: "Keys" }).click();
  await page.reload();
  await page.getByRole("button", { name: "default", exact: true }).click();
  await expect(dialog.getByText("Hidden", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  expect(reads).toEqual([]);
  const key = await copyKey(page, "default");
  expect(await copyKey(page, "default")).toBe(key);
  expect(reads).toEqual([{ id: "default" }, { id: "default" }]);

  const secretPath = "**/console/api/v1/key-secret";
  await page.route(secretPath, route => route.fulfill({ status: 503, json: { error: { message: "Key unavailable" } } }));
  await page.getByRole("row").filter({ hasText: "default" }).getByRole("button", { name: /Cop/ }).click();
  await expect(page.getByRole("alert")).toHaveText("Key unavailable");
  await page.unroute(secretPath);
  await page.evaluate(() => { window.denyCopy = true; });
  await page.getByRole("button", { name: "Copy key", exact: true }).click();
  const manualKey = dialog.getByLabel("Client key", { exact: true });
  await expect(manualKey).toBeVisible();
  expect(await manualKey.innerText()).toBe(key);
  await dialog.getByRole("button", { name: "Done" }).click();
  expect(await page.locator("body").innerText()).not.toContain(key);

  await page.evaluate(() => {
    window.denyCopy = false;
    window.deferCopy = true;
  });
  await page.getByRole("button", { name: "Copy key", exact: true }).click();
  await page.waitForFunction(() => typeof window.rejectCopy === "function");
  await page.getByRole("button", { name: "Create key" }).click();
  await dialog.getByLabel("Key ID").fill("draft");
  await page.evaluate(async () => {
    window.rejectCopy!(new Error("clipboard denied"));
    await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
    window.deferCopy = false;
  });
  await expect(dialog.getByLabel("Key ID")).toHaveValue("draft", { timeout: 2_000 });
  await dialog.getByRole("button", { name: "Cancel" }).click();

  await nav.getByRole("link", { name: "Models" }).click();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  const catalog: { id: string; name: string }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const [primary, secondary] = pickNonGoogleProviders(catalog);
  const cards = page.getByRole("article");
  await expect(cards.getByRole("heading")).toHaveText(catalog.map(provider => provider.name));
  await expect(cards.getByText("Not configured", { exact: true })).toHaveCount(catalog.length);
  const openrouter = page.getByRole("article", { name: primary.name, exact: true });
  await expect(openrouter.getByRole("button", { name: "Connect", exact: true })).toBeVisible();
  await openrouter.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(dialog).toHaveAccessibleName(`Connect ${primary.name}`);
  await expect(dialog.getByLabel("API Key", { exact: true })).toBeFocused();
  await dialog.getByLabel("API Key", { exact: true }).fill("temporary-provider-key");
  await dialog.getByRole("button", { name: "Save key", exact: true }).click();
  await dialog.getByRole("button", { name: "Add models", exact: true }).click();
  await expect(dialog.getByRole("heading", { name: primary.name, exact: true })).toBeVisible();
  await expect(dialog.getByRole("tab", { name: "From a provider" })).toHaveAttribute("aria-selected", "true");
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(cards.first().getByRole("heading")).toHaveText(primary.name);
  await expect(openrouter.getByText("Configured", { exact: true })).toBeVisible();
  await expect(openrouter).toContainText("No models yet");
  await openrouter.getByRole("button", { name: "Manage" }).click();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(openrouter.getByRole("button", { name: "Connect", exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Add models", exact: true }).click();
  const catalogPanel = dialog.getByRole("tabpanel", { name: "From a provider" });
  await dialog.getByRole("button", { name: secondary.name, exact: true }).click();
  await catalogPanel.getByLabel("API Key", { exact: true }).fill("discard-on-provider-change");
  await dialog.getByRole("button", { name: primary.name, exact: true }).click();
  await expect(catalogPanel.getByLabel("API Key", { exact: true })).toHaveValue("");
  await catalogPanel.getByLabel("API Key", { exact: true }).fill("fixture-provider-key");
  await dialog.getByRole("button", { name: "Save key", exact: true }).click();
  await expect(catalogPanel.getByLabel("API Key", { exact: true })).toHaveCount(0);
  await dialog.getByRole("searchbox", { name: "Filter or enter a model ID" }).fill("example/unlisted");
  await dialog.getByRole("checkbox", { name: /example\/unlisted/ }).check();
  await dialog.getByRole("button", { name: "Add 1 model", exact: true }).click();
  await openrouter.getByRole("button", { name: "Manage" }).click();
  await expect(dialog.getByRole("list", { name: "Added models" })).toContainText("example/unlisted");
  await page.keyboard.press("Escape");
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Add models", exact: true }).click();
  await dialog.getByRole("tab", { name: "Custom endpoint" }).click();
  await dialog.getByLabel("Client model name").fill(PUBLIC_MODEL);
  const endpoint = upstream + "/v1/chat/completions";
  await dialog.getByLabel("Base URL").fill(endpoint + "?fixture=secret&hint=/messages");
  await expect(dialog.getByLabel("API", { exact: true })).toHaveValue("chat-completions");
  await expect(dialog.getByRole("button", { name: "Add endpoint", exact: true })).toBeDisabled();
  await dialog.getByLabel("API Key", { exact: true }).fill(VENDOR_KEY);
  await dialog.getByRole("button", { name: "Add endpoint", exact: true }).click();
  await page.getByRole("button", { name: PUBLIC_MODEL, exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(dialog.getByLabel("Base URL")).toHaveValue(upstream + "/v1");
  await expect(dialog.getByLabel("API", { exact: true })).toHaveValue("chat-completions");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  const saved = await request(port, "GET", "/console/api/v1/models");
  expect(saved).toContainEqual(expect.objectContaining({ id: MODEL, has_url_query: true, has_api_key: true }));
  await nav.getByRole("link", { name: "Overview" }).click();
  return key;
}

async function verifyLaunchNavigation(page: Page, origin: string) {
  const version = execFileSync(binary, ["--version"], { encoding: "utf8", timeout: 15_000 }).trim().split(/\s+/)[1];
  await expect(page.locator(".brand-badge")).toHaveText("v" + version);
  await expect(page.getByRole("navigation", { name: "Navigation" }).getByRole("link")).toHaveText([
    "Overview", "Models", "Keys", "Logs", "Settings",
  ]);
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await page.getByRole("button", { name: "Command palette" }).click();
  await expect(page.getByRole("dialog")).not.toContainText("MCP");
  await page.keyboard.press("Escape");
  await page.keyboard.press("g");
  await page.keyboard.press("p");
  await expect(page).toHaveURL(origin + "/console/");
}

async function verifyCatalogRefresh(page: Page, port: number, origin: string) {
  const path = "**/console/api/v1/provider-catalog";
  const refreshPath = path + "/refresh";
  const previous: { id: string; name: string; models: { id: string }[] }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const [target] = pickNonGoogleProviders(previous);
  const models = Array.from({ length: 372 }, (_, i) => ({
    id: "fixture/refreshed-" + String(i).padStart(3, "0")
      + (i === 371 ? "-" + "extended-".repeat(16) + "model" : ""),
    type: "chat",
    apis: ["chat-completions"],
  }));
  const lastModel = models[models.length - 1].id;
  const updated = previous.map(provider => provider.id === target.id ? { ...provider, models } : provider);
  const reads: Route[] = [];
  const refreshes: Route[] = [];
  await page.route(refreshPath, route => { refreshes.push(route); });

  // Start with a fresh query cache. The browser receives an offline event while loopback stays available.
  await page.goto(origin + "/console/");
  const nav = page.getByRole("navigation", { name: "Navigation" });
  await expect(nav).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  const card = page.getByRole("article", { name: target.name, exact: true });
  await expect(card).toContainText(target.models.length + " in catalog");
  await expect(card).toContainText("1 model added");

  // Return the pre-refresh read after the manual refresh to exercise stale response ordering.
  await page.route(path, route => { reads.push(route); });
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect.poll(() => reads.length).toBe(1);
  expect(refreshes).toHaveLength(0);
  const staleRead = reads.shift()!;
  const refresh = page.getByRole("button", { name: "Refresh catalog", exact: true });
  await expect(refresh).toBeEnabled();
  await refresh.press("Enter");
  await expect.poll(() => refreshes.length).toBe(1);
  const sent = refreshes.shift()!;
  expect(sent.request().method()).toBe("POST");
  expect(sent.request().postData()).toBeNull();
  await expect(page.getByRole("button", { name: "Refreshing catalog…" })).toBeDisabled();
  await sent.fulfill({ json: updated });
  await expect(page.getByRole("status")).toHaveText("Catalog refreshed");
  await staleRead.fulfill({ json: previous });
  await expect(page.getByRole("button", { name: "Refresh", exact: true })).toBeEnabled();
  await expect(card).toContainText("372 in catalog");
  await expect(card).toContainText("1 model added");
  const search = page.getByRole("searchbox", { name: "Search this list" });
  await search.fill("unmatched-provider-fixture");
  await expect(page.getByText("No matches", { exact: true })).toBeVisible();
  await search.fill(lastModel);
  await expect(page.getByRole("article")).toHaveCount(1);
  await card.getByRole("button", { name: "Manage" }).click();
  const dialog = page.getByRole("dialog");
  const suggestions = dialog.getByRole("list", { name: "Suggested models" }).getByRole("listitem");
  await expect(suggestions).toHaveCount(372);
  await page.setViewportSize({ width: 390, height: 844 });
  await suggestions.last().scrollIntoViewIfNeeded();
  await expect(suggestions.last()).toHaveText(lastModel);
  await expect(suggestions.last()).toBeInViewport();
  expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1280, height: 720 });
  await search.fill("");

  await page.getByRole("button", { name: "中文", exact: true }).click();
  await expect(page.getByRole("status")).toHaveText("目录已刷新");
  await expect(card).toContainText("目录中有 372 个模型");
  await expect(card).toContainText("已添加 1 个模型");
  await page.getByRole("button", { name: "刷新目录", exact: true }).click();
  await expect.poll(() => refreshes.length).toBe(1);
  await expect(page.getByRole("button", { name: "正在刷新目录…" })).toBeDisabled();
  await refreshes.shift()!.fulfill({ status: 502, json: { error: { code: "catalog_refresh_failed" } } });
  await expect(page.getByRole("alert")).toContainText("刷新目录失败");
  await expect(card).toContainText("目录中有 372 个模型");
  await page.getByRole("button", { name: "EN", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("Could not refresh the catalog");

  // Keep the next local read pending while opening a form that consumes the refreshed query.
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Add models", exact: true }).click();
  await dialog.getByRole("button", { name: target.name, exact: true }).click();
  const model = dialog.getByRole("searchbox", { name: "Filter or enter a model ID" });
  const options = dialog.getByRole("checkbox");
  await expect(options).toHaveCount(372);
  await expect(options.last()).toHaveAccessibleName(lastModel);
  await page.unroute(path);
  await Promise.all(reads.map(read => read.fulfill({ json: updated })));
  await page.unroute(refreshPath);
  await model.fill("fixture/hand-entered");
  await dialog.getByRole("checkbox", { name: /fixture\/hand-entered/ }).check();
  await dialog.getByRole("button", { name: "Add 1 model", exact: true }).click();
  await expect(page.getByRole("button", { name: "fixture/hand-entered", exact: true })).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
}

async function verifyDestinationEdits(page: Page, port: number, upstream: string) {
  const catalog: { id: string; name: string }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const [primary, secondary] = pickNonGoogleProviders(catalog);
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("heading", { name: "Models", exact: true })).toBeVisible();
  await page.getByRole("button", { name: PUBLIC_MODEL, exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByLabel("Base URL").fill(upstream.replace("127.0.0.1", "localhost") + "/v1/messages");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveJSProperty("required", true);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  await page.getByRole("article", { name: primary.name, exact: true }).getByRole("button", { name: "Manage" }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByLabel("API Key", { exact: true }).fill("draft-for-provider");
  await dialog.getByRole("combobox", { name: "Provider", exact: true }).selectOption(secondary.id);
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveJSProperty("required", true);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await nav.getByRole("link", { name: "Logs" }).click();
}

function requestCount(page: Page) {
  return page.locator(".stats div").filter({ has: page.getByText("Requests", { exact: true }) }).locator("dd");
}

async function verifyRequestHistory(page: Page, port: number, origin: string, upstream: string, key: string) {
  await request(port, "POST", "/console/api/v1/mcps", {
    id: "files", url: upstream + "/tools", api_key: UPSTREAM, allowed_tools: ["broken"],
  }, { expect: 201 });
  const chat = (message: string) => request(port, "POST", "/v1/chat/completions", {
    model: PUBLIC_MODEL, messages: [{ role: "user", content: message }],
  }, { key });
  await chat("private-usage-fixture");
  expect((await mcp(port, key, "tools/call", "broken")).result.isError).toBe(true);
  expect((await request(port, "GET", "/console/api/v1/logs?kind=mcp"))[0].service).toBe("files");

  await page.getByRole("navigation", { name: "Navigation" }).getByRole("link", { name: "Overview" }).click();
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  const model = page.getByRole("button", { name: PUBLIC_MODEL, exact: true });
  await expect(model).toBeVisible();
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await expect(page.getByRole("button", { name: "files", exact: true })).toHaveCount(0);
  await expect(requestCount(page)).toHaveText("1");
  await model.click();
  const detail = page.getByRole("dialog");
  await expect(detail).toContainText(PUBLIC_MODEL);
  await expect(detail.getByText("6", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "View logs" }).click();
  await page.goto(origin + "/console/logs?kind=mcp");
  await expect(model).toBeVisible();
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await expect(page.getByRole("button", { name: "files", exact: true })).toHaveCount(0);

  // Cross the real cursor boundary and distinguish absent usage from a reported zero.
  for (let i = 0; i < 51; i++) await chat(i === 50 ? "zero-usage-fixture" : "usage-omitted");
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  const rows = page.locator("tbody tr");
  const tokens = detail.locator("dl div").filter({ hasText: "Total tokens" }).locator("dd");
  await expect(rows).toHaveCount(50);
  await rows.first().getByRole("button").click();
  await expect(tokens).toHaveText("0");
  await page.keyboard.press("Escape");
  await rows.nth(1).getByRole("button").click();
  await expect(tokens).toHaveText("—");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Load older requests" }).click();
  await expect(rows).toHaveCount(52);
  await rows.last().getByRole("button").click();
  await expect(tokens).toHaveText("6");
  await page.keyboard.press("Escape");

  const logsPath = "**/console/api/v1/logs?*";
  await page.route(logsPath, route => route.fulfill({ status: 503, json: { error: { message: "History unavailable" } } }));
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("History unavailable");
  await page.unroute(logsPath);
  await page.getByRole("button", { name: "Retry", exact: true }).click();
  await expect(rows.first()).toBeVisible();
}

async function verifyMobileNavigation(page: Page, key: string) {
  await page.getByRole("button", { name: "中文", exact: true }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByRole("heading", { name: "请求日志" })).toBeVisible();
  const menu = page.getByRole("button", { name: "导航" });
  await menu.click();
  await expect(page.getByRole("navigation", { name: "导航" }).getByRole("link")).toHaveText([
    "概览", "模型", "密钥", "日志", "设置",
  ]);
  await expect(page.getByRole("link", { name: "日志", exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole("link", { name: "概览", exact: true }).click();
  await expect(page.getByRole("heading", { name: "连接到 OpenLynx" })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await menu.click();
  await page.getByRole("link", { name: "密钥", exact: true }).click();
  const row = keyRow(page, "default");
  await row.getByRole("button", { name: "复制密钥" }).click();
  await expect(row.getByRole("button", { name: "已复制" })).toBeVisible();
  expect(await page.evaluate(() => window.copiedText)).toBe(key);
}

async function exerciseConsole(page: Page, port: number, origin: string, upstream: string) {
  const errors: string[] = [];
  const mcpReads: string[] = [];
  page.on("pageerror", error => { errors.push(String(error)); });
  page.on("request", req => {
    if (req.url().includes("/console/api/v1/mcps")) mcpReads.push(req.url());
  });
  await page.goto(origin + "/");
  await expect(page).toHaveURL(origin + "/console/");
  await expect(page.getByRole("heading", { name: "Connect to OpenLynx" })).toBeVisible();
  await expect(page.getByText("No requests yet")).toBeVisible();
  await expect(page.locator(".stats div").filter({ hasText: "Reported tokens" }).locator("dd")).toHaveText("—");
  await expect(page.getByText(origin + "/v1", { exact: true })).toBeVisible();
  await verifyLaunchNavigation(page, origin);
  const key = await test.step("Configure a provider, custom model and client credential", () => configureLlm(page, port, upstream));
  await test.step("Refresh the provider catalog while an older read is pending", () => verifyCatalogRefresh(page, port, origin));
  await test.step("Inspect usage and load older requests", () => verifyRequestHistory(page, port, origin, upstream, key));
  await test.step("Create, rotate and delete client keys", () => manageClientKeys(page, port));
  await test.step("Edit model and provider destinations", () => verifyDestinationEdits(page, port, upstream));
  await test.step("Navigate and copy a key on mobile in Chinese", () => verifyMobileNavigation(page, key));
  expect(mcpReads).toEqual([]);
  expect(errors).toEqual([]);
  return key;
}

async function verifyRetention(page: Page, port: number, origin: string, key: string) {
  await page.goto(origin + "/console/keys");
  expect(await copyKey(page, "default")).toBe(key);
  await page.getByRole("link", { name: "Logs", exact: true }).click();
  await expect(page.getByRole("button", { name: "aged-ui-request" })).toBeVisible();
  const before = (await request(port, "GET", "/console/api/v1/logs/summary?kind=llm")).requests;
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await page.reload();
  const days = page.getByLabel("Retention (days)");
  await expect(days).toHaveValue("7");
  await days.fill("1");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByRole("status")).toHaveText("Changes saved");
  await page.getByRole("link", { name: "Overview", exact: true }).click();
  await expect(page.getByText("Last 1 day", { exact: true })).toBeVisible();
  await expect(requestCount(page)).toHaveText(String(before - 1));
  await page.getByRole("link", { name: "View logs" }).click();
  await expect(page.locator("tbody tr").first()).toBeVisible();
  await expect(page.getByRole("button", { name: "aged-ui-request" })).toHaveCount(0);
}

test("manage models, keys and logs, then prune history after a gateway restart", async ({ context, browser }) => {
  await withTempDir("console-workflows", async directory => {
    const database = join(directory, "console.db");
    const key = await withFixtureUpstream(upstream =>
      withConsole(directory, "console", database, async (port, origin) => {
        const page = await consolePage(context);
        try {
          return await exerciseConsole(page, port, origin, upstream.url);
        } finally {
          await page.close();
        }
      }));

    // Only the test owns the stopped gateway's database while giving one request a known age.
    const db = new DatabaseSync(database);
    try {
      db.prepare(`INSERT INTO logs(kind, timestamp_ms, duration_ms, status, outcome, model)
                  VALUES ('llm', ?, 1, 200, 'complete', 'aged-ui-request')`).run(Date.now() - 2 * 86_400_000);
    } finally {
      db.close();
    }
    await withConsole(directory, "retention", database, async (port, origin) => {
      const page = await consolePage(browser);
      try {
        await verifyRetention(page, port, origin, key);
      } finally {
        await page.close();
      }
    });
  });
});

async function submitLogin(page: Page, password: string) {
  const field = page.getByLabel("Console password", { exact: true });
  await expect(field).toHaveAttribute("type", "password");
  await field.fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}

test("two models share a custom provider and its rotated key across a restart", async ({ page }) => {
  const models = ["model-a", "team/model-b"];
  const displayName = "Research gateway";
  const renamed = "Inference staging";
  const firstKey = "fixture-first-provider-key";
  const replacement = "fixture-rotated-provider-key";
  const query = "fixture-private-query";
  const path = "/lab/v1/chat/completions";
  let expectedKey = firstKey;
  await withTempDir("console-custom-provider", directory => withUpstream((req, res, body) => {
    expect(req.url).toBe(path + "?token=" + query);
    expect(req.headers["x-fixture-key"]).toBe(expectedKey);
    expect(req.headers.authorization).toBeUndefined();
    replyJson(res, { id: "chat", object: "chat.completion", created: 1, model: body.model,
      choices: [{ index: 0, message: { role: "assistant", content: body.model }, finish_reason: "stop" }] });
  }, async url => {
    const database = join(directory, "gateway.db");
    const providers = "/console/api/v1/providers";
    const dialog = page.getByRole("dialog");
    const nameField = dialog.getByLabel("Name", { exact: true });
    const card = (name: string) => page.getByRole("article", { name, exact: true });
    async function callBoth(port: number, key: string, expectedPublic = models) {
      for (let i = 0; i < models.length; i++) {
        const result = await request(port, "POST", "/v1/chat/completions",
          { model: expectedPublic[i], messages: [{ role: "user", content: "hello" }] }, { key });
        expect(result.choices[0].message.content).toBe(models[i]);
      }
    }

    const { key: client, providerId } = await withConsole(directory, "configure", database, async (port, origin) => {
      await page.goto(origin + "/console/models/providers");
      const add = page.getByRole("button", { name: "Add provider", exact: true });
      await expect(add).toBeVisible();
      await add.click();
      await expect(nameField).toBeVisible();
      await nameField.fill(displayName);
      const endpoint = dialog.getByLabel("Base URL");
      const apiSelect = dialog.getByLabel("API", { exact: true });
      const header = dialog.getByLabel("Authentication header");
      const effective = dialog.getByLabel("Effective endpoint");
      const pasted = url + "/archive/v1/messages?token=" + query;
      await endpoint.fill(pasted);
      await expect(apiSelect).toHaveValue("messages");
      await dialog.getByLabel("API Key", { exact: true }).fill("  " + firstKey + "  ");
      await expect(header).toHaveText(/^x-api-key:\s*[•*]+$/i);
      await endpoint.fill(url + "/lab/v1?token=" + query);
      await apiSelect.selectOption("chat-completions");
      await expect(effective).toContainText(url + path);
      await expect(effective).not.toContainText(query);
      await expect(header).toHaveText(/^Authorization:\s*Bearer [•*]+$/i);
      await dialog.getByText("Advanced options", { exact: true }).click();
      const auth = dialog.getByRole("combobox", { name: "Authentication" });
      await auth.selectOption({ label: "Custom header" });
      await dialog.getByLabel("Header name").fill("X-Fixture-Key");
      await expect(header).toHaveText(/^X-Fixture-Key:\s*[•*]+$/i);
      const [created] = await Promise.all([
        page.waitForResponse(r => r.url() === origin + providers && r.request().method() === "POST"),
        dialog.getByRole("button", { name: "Add provider", exact: true }).click(),
      ]);
      const createdJson = await created.json();
      expect(createdJson.id).toMatch(/^openlynx-[0-9a-f]{8}$/);
      const createdId: string = createdJson.id;
      await expect(dialog.getByRole("tab", { name: "From a provider" })).toHaveAttribute("aria-selected", "true");
      await expect(dialog.getByRole("heading", { name: displayName, exact: true })).toBeVisible();
      await dialog.getByRole("searchbox", { name: "Find a provider…" }).fill(displayName);
      await expect(dialog.getByRole("button", { name: displayName })).toHaveAttribute("aria-pressed", "true");
      for (const model of models) {
        const modelInput = dialog.getByRole("searchbox", { name: "Upstream model ID" });
        await modelInput.fill(model);
        await modelInput.press("Enter");
      }
      await dialog.getByRole("button", { name: "Add 2 models" }).click();
      await expect(dialog).toHaveCount(0);
      const { key } = await request(port, "POST", "/console/api/v1/key-secret", { id: "default" });
      const listed = await request(port, "GET", "/v1/models", undefined, { key });
      expect(listed.data.map((m: { id: string }) => m.id).sort()).toEqual(models);
      const bindings = await request(port, "GET", "/console/api/v1/models");
      for (const model of models) {
        expect(bindings).toContainEqual(expect.objectContaining({ id: createdId + "/" + model, has_api_key: false }));
      }
      await callBoth(port, key);

      const search = page.getByRole("searchbox", { name: "Search this list" });
      for (const term of [displayName.toLowerCase(), createdId]) {
        await search.fill(term);
        await expect(page.getByRole("article")).toHaveCount(1);
        await expect(card(displayName)).toBeVisible();
      }
      await search.fill("");
      await card(displayName).getByRole("button", { name: "Manage" }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await expect(nameField).toHaveValue(displayName);
      await nameField.fill(renamed);
      await expect(dialog.getByLabel("Base URL")).toHaveValue(url + "/lab/v1");
      await expect(dialog.getByLabel("API", { exact: true })).toHaveValue("chat-completions");
      await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
      await dialog.getByLabel("API Key", { exact: true }).fill(replacement);
      const providerUrl = providers + "/" + createdId;
      const [updated] = await Promise.all([
        page.waitForResponse(r => r.url() === origin + providerUrl && r.request().method() === "PUT"),
        dialog.getByRole("button", { name: "Save", exact: true }).click(),
      ]);
      await expect(dialog).toHaveCount(0);
      await expect(card(renamed)).toBeVisible();
      expectedKey = replacement;
      await callBoth(port, key);

      // Edit model-a to use a client alias and verify routing uses the alias while sending model-a upstream.
      await page.getByRole("navigation", { name: "Navigation" }).getByRole("link", { name: "Models" }).click();
      await page.getByRole("button", { name: "model-a", exact: true }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await dialog.getByLabel("Client model", { exact: true }).fill("alias-a");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "alias-a", exact: true })).toBeVisible();
      await callBoth(port, key, ["alias-a", "team/model-b"]);

      const rows = await request(port, "GET", providers);
      expect(rows).toEqual([expect.objectContaining({
        id: createdId, name: renamed, api_base: url + path, has_url_query: true, has_api_key: true,
      })]);
      const views = JSON.stringify([
        rows, createdJson, await updated.json(), await request(port, "GET", providerUrl), bindings, listed,
      ]);
      for (const secret of [query, firstKey, replacement]) expect(views).not.toContain(secret);
      return { key, providerId: createdId };
    });
    await withConsole(directory, "reopen", database, async (port, origin) => {
      await callBoth(port, client, ["alias-a", "team/model-b"]);
      await request(port, "POST", providers, { id: "unnamed-lab", api_base: url + path, api_key: firstKey }, { expect: 201 });
      await page.goto(origin + "/console/models/providers");
      await expect(card("unnamed-lab")).toBeVisible();
      await card(renamed).getByRole("button", { name: "Manage" }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await nameField.fill("Lab EU");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(card("Lab EU")).toBeVisible();
      expect((await request(port, "GET", providers + "/" + providerId)).name).toBe("Lab EU");
      await callBoth(port, client, ["alias-a", "team/model-b"]);
    });
  }));
});

test("the protocol path picker resolves base URLs and preserves query parameters", async ({ page }) => {
  await withTempDir("console-protocol-picker", directory =>
    withConsole(directory, "protocols", join(directory, "gateway.db"), async (_port, origin) => {
      const dialog = page.getByRole("dialog");
      const endpoint = dialog.getByLabel("Base URL");
      const apiSelect = dialog.getByLabel("API", { exact: true });
      const effective = dialog.getByLabel("Effective endpoint");
      await page.setViewportSize({ width: 320, height: 620 });
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("button", { name: "Add provider" }).click();
      await expect(apiSelect).toBeVisible();
      await endpoint.fill(origin + "/gateway/v1/messages?sig=test%2Bvalue");
      await expect(apiSelect).toHaveValue("messages");
      await expect(effective).toContainText(origin + "/gateway/v1/messages?••••");
      await apiSelect.selectOption("responses");
      await expect(effective).toContainText(origin + "/gateway/v1/responses?••••");
      await endpoint.fill("lab.example/gateway/v1");
      await apiSelect.selectOption("messages");
      await expect(effective).toContainText("https://lab.example/gateway/v1/messages");

      await page.goto(origin + "/console/models");
      await page.getByRole("button", { name: "Add models", exact: true }).first().click();
      await dialog.getByRole("tab", { name: "Custom endpoint" }).click();
      await dialog.getByLabel("Client model name").fill("my-model");
      await dialog.getByRole("tabpanel", { name: "Custom endpoint" }).getByLabel("API Key", { exact: true }).fill("fixture-key");
      await endpoint.fill(origin);
      await apiSelect.selectOption("generate-content");
      await expect(effective).toContainText(origin + "/v1beta/models/my-model:generateContent");
      await dialog.getByLabel("Upstream model ID").fill("upstream-model");
      await expect(effective).toContainText(origin + "/v1beta/models/upstream-model:generateContent");
      await expect(dialog.getByRole("button", { name: "Add endpoint" })).toBeEnabled();
    }));
});

test("endpoint suggestions preserve deployment paths and honor Gemini query rules", async ({ page }) => {
  await withTempDir("console-endpoint-suggestions", directory =>
    withConsole(directory, "endpoints", join(directory, "gateway.db"), async (_port, origin) => {
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("button", { name: "Add provider" }).click();
      const dialog = page.getByRole("dialog");
      const endpoint = dialog.getByLabel("Base URL");
      const apiSelect = dialog.getByLabel("API", { exact: true });
      const effective = dialog.getByLabel("Effective endpoint");
      await expect(endpoint).toBeVisible();
      await endpoint.fill(origin);
      await apiSelect.selectOption("generate-content");
      await expect(effective).toContainText(origin + "/v1beta/models/{model}:generateContent");
      await expect(dialog.getByLabel("Authentication header")).toHaveText(/^x-goog-api-key:\s*[•*]+$/i);

      await endpoint.fill(origin + "/deployments/chat/");
      await apiSelect.selectOption("messages");
      await expect(effective).toContainText(origin + "/deployments/chat/messages");

      await endpoint.fill(origin + "?project=lab");
      await apiSelect.selectOption("generate-content");
      await expect(effective).toBeVisible();
      await endpoint.fill(origin + "?alt=sse");
      await expect(effective).toHaveCount(0);

      await endpoint.fill(origin + "/lab/models/%7bmodel%7d:generateContent?version=1");
      await expect(apiSelect).toHaveValue("generate-content");
      await expect(effective).toContainText(/\/lab\/models\/(?:\{model\}|%7[bB]model%7[dD]):generateContent\?••••/);
      await expect(dialog.getByLabel("Authentication header")).toHaveText(/^x-goog-api-key:\s*[•*]+$/i);
    }));
});

test("select models across providers on mobile and retry only unsaved models", async ({ page }) => {
  await withTempDir("console-model-picker", directory =>
    withConsole(directory, "picker", join(directory, "gateway.db"), async (port, origin) => {
      const catalog: { id: string; name: string; models: { id: string }[] }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
      const [first, second] = pickNonGoogleProviders(catalog);
      for (const id of [first.id, second.id]) {
        await request(port, "POST", "/console/api/v1/providers", { id, api_key: "fixture-key" }, { expect: 201 });
      }
      const models = first.models.map(m => m.id);
      // The longest ID only matches itself, even when the catalog contains versioned variants.
      const name = models.reduce((longest, id) => id.length > longest.length ? id : longest);
      await page.setViewportSize({ width: 390, height: 844 });
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("article", { name: first.name, exact: true }).getByRole("button", { name: /in catalog/ }).click();
      const dialog = page.getByRole("dialog");
      const provider = dialog.getByRole("combobox", { name: "Provider", exact: true });
      await expect(provider).toHaveValue(first.id);
      const filter = dialog.getByRole("searchbox", { name: "Filter or enter a model ID" });
      await filter.fill(name);
      await dialog.getByRole("button", { name: "Select all" }).click();
      await expect(dialog.getByRole("button", { name: "Add 1 model" })).toBeEnabled();
      await provider.selectOption(second.id);
      const unlisted = "fixture/mobile-model";
      await filter.fill(unlisted);
      await dialog.getByRole("checkbox", { name: /fixture\/mobile-model/ }).check();
      await dialog.getByRole("tab", { name: "From a provider" }).press("End");
      await expect(dialog.getByRole("tab", { name: "Custom endpoint" })).toBeFocused();
      await dialog.getByRole("tab", { name: "Custom endpoint" }).press("Home");
      await expect(dialog.getByRole("button", { name: "Add 2 models" })).toBeEnabled();
      expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);

      const posts: string[] = [];
      await page.route("**/console/api/v1/models", async route => {
        if (route.request().method() === "POST") {
          posts.push(route.request().postDataJSON().id);
          if (posts.length === 2) {
            await route.fulfill({ status: 503, json: { error: { message: "Fixture write interrupted" } } });
            return;
          }
        }
        await route.continue();
      });
      await dialog.getByRole("button", { name: "Add 2 models" }).click();
      await expect(dialog.getByRole("alert")).toContainText("Fixture write interrupted");
      await dialog.getByRole("button", { name: "Add 1 model" }).click();
      await expect(dialog).toHaveCount(0);
      expect(posts).toEqual([first.id + "/" + name, second.id + "/" + unlisted, second.id + "/" + unlisted]);
      const stored: { id: string }[] = await request(port, "GET", "/console/api/v1/models");
      expect(stored.map(row => row.id).sort()).toEqual([first.id + "/" + name, second.id + "/" + unlisted].sort());
    }));
});

async function verifyConsoleLogin(profile: BrowserContext, port: number, origin: string) {
  const first = " first console fixture ";
  const second = "replacement console fixture";
  const settings = await consolePage(profile);
  await settings.goto(origin + "/console/settings");
  await expect(settings.getByRole("heading", { name: "Console password" })).toBeVisible();
  const current = settings.getByLabel("Current password");
  const newPassword = settings.getByLabel("New password", { exact: true });
  const confirm = settings.getByLabel("Confirm new password");
  await expect(current).toHaveCount(0);
  await expect(settings.getByRole("button", { name: "Sign out" })).toHaveCount(0);
  await newPassword.fill(first);
  await confirm.fill("mismatch");
  await settings.getByRole("button", { name: "Set password" }).click();
  await expect(settings.getByRole("alert")).toContainText("match");

  const keys = await consolePage(profile);
  const deepLink = origin + "/console/keys?from=bookmark";
  await keys.goto(deepLink);
  await keys.evaluate(() => { window.denyCopy = true; });
  await keys.getByRole("button", { name: "Copy key", exact: true }).click();
  const secret = keys.getByRole("dialog").getByLabel("Client key", { exact: true });
  await expect(secret).toBeVisible();
  const fixtureKey = await secret.innerText();
  await confirm.fill(first);
  await settings.getByRole("button", { name: "Set password" }).click();
  for (const tab of [settings, keys]) {
    await expect(tab.getByRole("heading", { name: "Sign in to OpenLynx" })).toBeVisible();
    await expect(tab.getByRole("navigation")).toHaveCount(0);
  }
  expect(await keys.locator("body").innerText()).not.toContain(fixtureKey);

  const reads: string[] = [];
  keys.on("request", req => {
    if (req.url().includes("/console/api/v1/")) reads.push(req.url().split("/api/v1/")[1]);
  });
  await keys.setViewportSize({ width: 390, height: 844 });
  const sessionPath = "**/console/api/v1/session";
  await keys.route(sessionPath, route => route.fulfill({ status: 503, json: { error: { code: "unavailable" } } }));
  await keys.reload();
  await expect(keys.getByRole("alert")).toContainText("Could not check console access");
  await keys.unroute(sessionPath);
  await keys.getByRole("button", { name: "Retry" }).click();
  await keys.getByRole("button", { name: "中文" }).click();
  await expect(keys.getByLabel("控制台密码")).toBeVisible();
  expect(await keys.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await keys.getByRole("button", { name: "EN", exact: true }).click();
  await submitLogin(keys, first.trim());
  await expect(keys.getByRole("alert")).toBeVisible();
  expect(new Set(reads)).toEqual(new Set(["session"]));
  await submitLogin(keys, first);
  const defaultKey = keys.getByRole("button", { name: "default", exact: true });
  await expect(defaultKey).toBeVisible();
  await expect(keys).toHaveURL(deepLink);
  expect(await keys.locator("body").innerText()).not.toContain(fixtureKey);

  await settings.reload();
  await current.fill("incorrect");
  await newPassword.fill(second);
  await confirm.fill(second);
  const change = settings.getByRole("button", { name: "Change password" });
  await change.click();
  await expect(settings.getByRole("alert")).toContainText("current password");
  await current.fill(first);
  await change.click();
  for (const tab of [settings, keys]) await expect(tab.getByLabel("Console password", { exact: true })).toBeVisible();
  await submitLogin(settings, first);
  await expect(settings.getByRole("alert")).toBeVisible();
  await submitLogin(settings, second);
  await expect(current).toHaveValue("");

  // Revoke the server session without sending the UI's cross-tab notification.
  const status = await settings.evaluate(async () => (await fetch("/console/api/v1/session", { method: "DELETE" })).status);
  expect(status).toBe(204);
  await settings.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(settings.getByLabel("Console password", { exact: true })).toBeVisible();
  await expect(current).toHaveCount(0);
  await expect(keys.getByLabel("Console password", { exact: true })).toBeVisible();
  const pending: Route[] = [];
  const keysPath = "**/console/api/v1/keys";
  await keys.route(keysPath, route => { pending.push(route); });
  await submitLogin(settings, second);
  await expect.poll(() => pending.length).toBe(1);
  // A new session must wait for its own response before showing cached key metadata.
  await expect(keys.getByRole("status")).toHaveText("Loading…");
  await expect(defaultKey).toHaveCount(0);
  await pending[0].continue();
  await expect(defaultKey).toBeVisible();
  await settings.getByRole("button", { name: "Sign out" }).click();
  for (const tab of [settings, keys]) {
    await expect(tab.getByLabel("Console password", { exact: true })).toBeVisible();
    expect(await tab.evaluate(([a, b]) =>
      Object.values(localStorage).every(value => !value.includes(a) && !value.includes(b)), [first, second])).toBe(true);
  }

  await keys.unroute(keysPath);
  await submitLogin(settings, second);
  const remove = settings.getByRole("button", { name: "Remove password", exact: true });
  await remove.click();
  await expect(current).toBeFocused();
  await expect(newPassword).toHaveCount(0);
  await settings.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(change).toBeVisible();
  await remove.click();
  await current.fill("incorrect");
  await remove.click();
  await expect(settings.getByRole("alert")).toContainText("current password");
  await current.fill(second);
  await remove.click();
  await expect(settings.getByRole("button", { name: "Set password" })).toBeVisible();
  await expect(settings).toHaveURL(origin + "/console/settings");
  expect((await profile.cookies()).map(cookie => cookie.name)).not.toContain(`openlynx_console_${port}`);
  await expect(remove).toHaveCount(0);
  await expect(current).toHaveCount(0);
  await expect(defaultKey).toBeVisible();
  await expect(keys.getByRole("button", { name: "Sign out" })).toHaveCount(0);
}

test("password setup, rotation, revocation and removal synchronize two console tabs", async ({ context }) => {
  await withTempDir("console-login", async directory => {
    await withConsole(directory, "login", join(directory, "login.db"), (port, origin) =>
      verifyConsoleLogin(context, port, origin));
  });
});
