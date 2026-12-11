#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readdir, readFile, unlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..");
const PROVIDERS_DIR = join(ROOT, "crates/openlynx-provider/src/providers");
const ICONS_DIR = join(ROOT, "console/src/assets/icons");
const MODELS_DEV_PROVIDER_URL = "https://models.dev/experimental/v2.0/providers";
const MODELS_DEV_LOGO_URL = "https://models.dev/logos";

const API_META = {
  "chat-completions": { variant: "Api::ChatCompletions", suffix: "/chat/completions" },
  responses: { variant: "Api::Responses", suffix: "/responses" },
  messages: { variant: "Api::Messages", suffix: "/messages" },
  "generate-content": { variant: "Api::GenerateContent", suffix: "/models/{model}:generateContent" },
  embeddings: { variant: "Api::Embeddings", suffix: "/embeddings" },
};

const CHAT_TIEBREAK = ["generate-content", "responses", "messages", "chat-completions"];
const MAX_RESOURCE_ID_BYTES = 2048;

function usage() {
  console.error(
    "Usage:\n" +
      "  node scripts/provider.mjs <provider-id> [more-ids...] [--auth protocol|bearer]\n" +
      "  node scripts/provider.mjs --all [--auth protocol|bearer]\n" +
      "  node scripts/provider.mjs --remove <provider-id> [more-ids...] [--with-logo]",
  );
  process.exit(1);
}

function parseArgs(argv) {
  const ids = [];
  let all = false;
  let auth = null;
  let fromDir = null;
  let skipLogo = false;
  let remove = false;
  let withLogo = false;

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--all") {
      all = true;
    } else if (arg === "--skip-logo") {
      skipLogo = true;
    } else if (arg === "--remove") {
      remove = true;
    } else if (arg === "--with-logo") {
      withLogo = true;
    } else if (arg === "--auth") {
      auth = argv[++i] ?? usage();
      if (auth !== "protocol" && auth !== "bearer") usage();
    } else if (arg === "--from-dir") {
      fromDir = argv[++i] ?? usage();
    } else if (arg.startsWith("-")) {
      usage();
    } else {
      ids.push(arg.trim());
    }
  }
  if (remove && (all || auth !== null || fromDir !== null || skipLogo)) usage();
  if (withLogo && !remove) usage();
  return { ids, all, auth, fromDir, skipLogo, remove, withLogo };
}

function moduleNameFor(id) {
  let name = id.replace(/[^a-zA-Z0-9_]/g, "_");
  if (/^[0-9]/.test(name)) name = "p_" + name;
  return name;
}

function escapeRustStr(value) {
  return JSON.stringify(value);
}

function validGeminiModel(model) {
  const trimmed = model.startsWith("models/") ? model.slice("models/".length) : model;
  return (
    trimmed !== "" &&
    trimmed !== "." &&
    trimmed !== ".." &&
    /^[A-Za-z0-9._-]+$/.test(trimmed)
  );
}

function acceptsCatalogModel(providerId, modelId) {
  if (!modelId || modelId.trim() !== modelId) return false;
  if (/[\x00-\x1f\x7f]/.test(modelId)) return false;
  if (Buffer.byteLength(`${providerId}/${modelId}`, "utf8") > MAX_RESOURCE_ID_BYTES) return false;
  if (providerId === "google" && !validGeminiModel(modelId)) return false;
  return true;
}

async function fetchProviderJson(id, fromDir) {
  if (fromDir) {
    for (const candidate of [`models-dev-${id}.json`, `${id}.json`]) {
      const path = join(fromDir, candidate);
      if (existsSync(path)) {
        return JSON.parse(await readFile(path, "utf8"));
      }
    }
  }
  const url = `${MODELS_DEV_PROVIDER_URL}/${encodeURIComponent(id)}.json`;
  const response = await fetch(url, { headers: { Accept: "application/json" } });
  if (!response.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${response.status}`);
  }
  return response.json();
}

async function fetchLogo(id) {
  const url = `${MODELS_DEV_LOGO_URL}/${encodeURIComponent(id)}.svg`;
  const response = await fetch(url);
  if (response.status === 404) {
    console.warn(`  logo: ${url} returned 404, skipping`);
    return;
  }
  if (!response.ok) {
    console.warn(`  logo: ${url} returned HTTP ${response.status}, skipping`);
    return;
  }
  const svg = await response.text();
  if (!/<svg\b/i.test(svg)) {
    console.warn(`  logo: ${url} did not return valid SVG, skipping`);
    return;
  }
  await mkdir(ICONS_DIR, { recursive: true });
  const target = join(ICONS_DIR, `${id}.svg`);
  await writeFile(target, svg.endsWith("\n") ? svg : svg + "\n", "utf8");
  console.log(`  logo: saved ${target}`);
}

async function existingAuth(modFile, id) {
  if (existsSync(modFile)) {
    const content = await readFile(modFile, "utf8");
    if (content.includes("Auth::Bearer")) return "bearer";
    if (content.includes("Auth::Protocol")) return "protocol";
  }
  return id === "openrouter" ? "bearer" : "protocol";
}

function buildProviderData(data, authMode) {
  const id = data.id;
  if (!id || typeof id !== "string") {
    throw new Error("Provider JSON is missing string field `id`");
  }
  const name = typeof data.name === "string" && data.name.trim() ? data.name : id;
  const doc = typeof data.doc === "string" && data.doc.trim() ? data.doc.trim() : null;
  const keyEnv =
    Array.isArray(data.env) && typeof data.env[0] === "string" && data.env[0].trim()
      ? data.env[0].trim()
      : null;

  const rawModels = Object.values(data.models ?? {});
  const recommendedCounts = new Map();
  const apiBases = new Map();
  const models = [];

  for (const model of rawModels) {
    if (model.status === "deprecated") continue;
    if (model.type !== "chat" && model.type !== "embedding") continue;
    const apiMap = model.api ?? {};
    const supportedApis = Object.keys(apiMap)
      .filter((key) => Object.hasOwn(API_META, key))
      .sort((a, b) => Object.keys(API_META).indexOf(a) - Object.keys(API_META).indexOf(b));
    if (supportedApis.length === 0) continue;
    if (!acceptsCatalogModel(id, model.id)) continue;

    if (model.recommended_api && Object.hasOwn(API_META, model.recommended_api)) {
      recommendedCounts.set(
        model.recommended_api,
        (recommendedCounts.get(model.recommended_api) ?? 0) + 1,
      );
    }
    for (const apiKey of supportedApis) {
      const base = apiMap[apiKey]?.base_url;
      if (typeof base === "string" && base.trim() && !apiBases.has(apiKey)) {
        apiBases.set(apiKey, base.trim().replace(/\/+$/, ""));
      }
    }

    const context =
      typeof model.limit?.context === "number" && model.limit.context > 0
        ? Math.trunc(model.limit.context)
        : null;
    const output =
      typeof model.limit?.output === "number" && model.limit.output > 0
        ? Math.trunc(model.limit.output)
        : null;
    const reasoning = Boolean(model.capabilities?.reasoning?.supported);
    const tools = Boolean(model.capabilities?.tools?.supported);
    const inputs = Array.isArray(model.modalities?.input) ? model.modalities.input : [];
    const vision = inputs.some((item) => item.startsWith("image/") || item === "application/pdf");

    models.push({
      id: model.id,
      type: model.type,
      apis: supportedApis,
      context,
      output,
      reasoning,
      tools,
      vision,
    });
  }

  models.sort((a, b) => a.id.localeCompare(b.id));
  if (models.length === 0) {
    throw new Error(`Provider '${id}' has no supported chat or embedding models`);
  }

  const chatApis = [...apiBases.keys()].filter((key) => key !== "embeddings");
  chatApis.sort(
    (a, b) =>
      (recommendedCounts.get(b) ?? 0) - (recommendedCounts.get(a) ?? 0) ||
      CHAT_TIEBREAK.indexOf(a) - CHAT_TIEBREAK.indexOf(b),
  );
  const orderedApis = [...chatApis, ...(apiBases.has("embeddings") ? ["embeddings"] : [])];
  if (orderedApis.length === 0) {
    throw new Error(`Provider '${id}' has no HTTP base_url endpoints for supported APIs`);
  }

  const primaryOrigin = new URL(apiBases.get(orderedApis[0])).origin;
  const endpoints = [];
  for (const apiKey of orderedApis) {
    const base = apiBases.get(apiKey);
    const fullUrl = `${base}${API_META[apiKey].suffix}`;
    if (new URL(fullUrl).origin !== primaryOrigin) {
      console.warn(`  skipping cross-origin endpoint for ${id}/${apiKey}: ${fullUrl}`);
      continue;
    }
    endpoints.push({ api: apiKey, url: fullUrl });
  }
  if (endpoints.length === 0) {
    throw new Error(`Provider '${id}' has no valid same-origin endpoints`);
  }

  return { id, name, doc, keyEnv, authMode, endpoints, models };
}

function renderProviderRust(p) {
  const endpointsLines = p.endpoints
    .map(
      (e) =>
        `        ProviderEndpoint {\n            api: ${API_META[e.api].variant},\n            url: ${escapeRustStr(e.url)},\n        },`,
    )
    .join("\n");

  const modelsLines = p.models
    .map((m) => {
      const apis = m.apis.map((a) => API_META[a].variant).join(", ");
      const modelType = m.type === "embedding" ? "ModelType::Embedding" : "ModelType::Chat";
      const context = m.context === null ? "None" : `Some(${m.context})`;
      const output = m.output === null ? "None" : `Some(${m.output})`;
      return (
        `        ModelInfo {\n` +
        `            id: ${escapeRustStr(m.id)},\n` +
        `            r#type: ${modelType},\n` +
        `            apis: &[${apis}],\n` +
        `            context: ${context},\n` +
        `            output: ${output},\n` +
        `            reasoning: ${m.reasoning},\n` +
        `            tools: ${m.tools},\n` +
        `            vision: ${m.vision},\n` +
        `        },`
      );
    })
    .join("\n");

  const authVariant = p.authMode === "bearer" ? "Auth::Bearer" : "Auth::Protocol";
  const docExpr = p.doc ? `Some(${escapeRustStr(p.doc)})` : "None";
  const keyEnvExpr = p.keyEnv ? `Some(${escapeRustStr(p.keyEnv)})` : "None";

  return (
    `// Generated from models.dev experimental/v2.0/providers/${p.id}.json. Run \`make provider ID=${p.id}\` to refresh.\n` +
    `use crate::{Api, Auth, ModelInfo, ModelType, Provider, ProviderEndpoint};\n\n` +
    `pub const PROVIDER: Provider = Provider {\n` +
    `    id: ${escapeRustStr(p.id)},\n` +
    `    name: ${escapeRustStr(p.name)},\n` +
    `    doc: ${docExpr},\n` +
    `    key_env: ${keyEnvExpr},\n` +
    `    models: &[\n${modelsLines}\n    ],\n` +
    `    endpoints: &[\n${endpointsLines}\n    ],\n` +
    `    auth: ${authVariant},\n` +
    `};\n`
  );
}

async function regenerateModRs() {
  const files = (await readdir(PROVIDERS_DIR))
    .filter((file) => file.endsWith(".rs") && file !== "mod.rs")
    .sort();
  const entries = [];
  for (const file of files) {
    const text = await readFile(join(PROVIDERS_DIR, file), "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    const id = match?.[1] ?? file.replace(/\.rs$/, "");
    const modName = file.replace(/\.rs$/, "");
    entries.push({ id, modName });
  }
  entries.sort((a, b) => a.id.localeCompare(b.id));

  const mods = entries.map((e) => `mod ${e.modName};`).join("\n");
  const list = entries.map((e) => `    &${e.modName}::PROVIDER,`).join("\n");
  const content =
    `// Generated by scripts/provider.mjs. Do not edit manually.\n` +
    `use crate::Provider;\n\n` +
    `${mods}\n\n` +
    `pub const PROVIDERS: &[&Provider] = &[\n${list}\n];\n`;
  await writeFile(join(PROVIDERS_DIR, "mod.rs"), content, "utf8");
}

async function discoverExistingProviderIds() {
  if (!existsSync(PROVIDERS_DIR)) return [];
  const files = (await readdir(PROVIDERS_DIR)).filter((f) => f.endsWith(".rs") && f !== "mod.rs");
  const ids = [];
  for (const file of files) {
    const text = await readFile(join(PROVIDERS_DIR, file), "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    if (match?.[1]) ids.push(match[1]);
  }
  return ids.sort();
}

async function removeProviders(ids, withLogo) {
  if (!existsSync(PROVIDERS_DIR)) {
    throw new Error("Providers directory does not exist");
  }
  const files = (await readdir(PROVIDERS_DIR)).filter((f) => f.endsWith(".rs") && f !== "mod.rs");
  const byId = new Map();
  for (const file of files) {
    const fullPath = join(PROVIDERS_DIR, file);
    const text = await readFile(fullPath, "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    const id = match?.[1] ?? file.replace(/\.rs$/, "");
    byId.set(id, fullPath);
    byId.set(file.replace(/\.rs$/, ""), fullPath);
  }

  const uniqueTargets = new Map();
  for (const rawId of ids) {
    const id = rawId.trim();
    const targetFile = byId.get(id);
    if (!targetFile) {
      throw new Error(`Built-in provider '${id}' not found`);
    }
    uniqueTargets.set(targetFile, id);
  }

  if (files.length - uniqueTargets.size < 1) {
    throw new Error("Cannot remove all built-in providers; at least one provider must remain");
  }

  for (const [targetFile, id] of uniqueTargets) {
    await unlink(targetFile);
    console.log(`Removed provider '${id}' (${targetFile})`);
    if (withLogo) {
      const logoFile = join(ICONS_DIR, `${id}.svg`);
      if (existsSync(logoFile)) {
        await unlink(logoFile);
        console.log(`  logo: removed ${logoFile}`);
      }
    }
  }

  await regenerateModRs();
  execFileSync("cargo", ["fmt", "--package", "openlynx-provider"], {
    cwd: ROOT,
    stdio: "inherit",
  });
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.remove) {
    if (options.ids.length === 0) usage();
    await removeProviders(options.ids, options.withLogo);
    console.log("Done.");
    return;
  }
  const targetIds = options.all ? await discoverExistingProviderIds() : options.ids;
  if (targetIds.length === 0) usage();

  await mkdir(PROVIDERS_DIR, { recursive: true });
  for (const id of targetIds) {
    console.log(`Syncing provider '${id}'...`);
    const modName = moduleNameFor(id);
    const targetFile = join(PROVIDERS_DIR, `${modName}.rs`);
    const authMode = options.auth ?? (await existingAuth(targetFile, id));
    const json = await fetchProviderJson(id, options.fromDir);
    const parsed = buildProviderData(json, authMode);
    await writeFile(targetFile, renderProviderRust(parsed), "utf8");
    console.log(
      `  rust: wrote ${targetFile} (${parsed.models.length} models, ${parsed.endpoints.length} endpoints)`,
    );
    if (!options.skipLogo) {
      await fetchLogo(id);
    }
  }

  await regenerateModRs();
  execFileSync("cargo", ["fmt", "--package", "openlynx-provider"], {
    cwd: ROOT,
    stdio: "inherit",
  });
  console.log("Done.");
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
});
