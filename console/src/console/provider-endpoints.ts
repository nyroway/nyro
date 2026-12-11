import type { ApiId } from "./api";

const bearerHeader = "Authorization: Bearer ••••";

export interface ProtocolDef {
  id: ApiId;
  name: string;
  suffix: string;
  header: string;
}

const gemini: ProtocolDef = {
  id: "generate-content",
  name: "generate-content",
  suffix: "models/{model}:generateContent",
  header: "x-goog-api-key: ••••",
};

export const protocols: ProtocolDef[] = [
  { id: "chat-completions", name: "chat-completions", suffix: "chat/completions", header: bearerHeader },
  { id: "responses", name: "responses", suffix: "responses", header: bearerHeader },
  { id: "messages", name: "messages", suffix: "messages", header: "x-api-key: ••••" },
  { id: "embeddings", name: "embeddings", suffix: "embeddings", header: bearerHeader },
  gemini,
];

export function protocolById(id: ApiId): ProtocolDef {
  return protocols.find(p => p.id === id) ?? protocols[0];
}

function parseEndpoint(raw: string) {
  const match = /^(https?:\/\/[^/?#]+)([^?#]*)(\?[^#]*)?$/i.exec(raw);
  if (!match || match[1].includes("@") || /[\\\s]/.test(raw)) return;
  try {
    const url = new URL(raw);
    if (!url.hostname || url.port === "0") return;
  } catch { return; }
  // Keep the original prefix, braces and signed query exactly as the user entered them.
  return { origin: match[1], path: match[2], query: match[3] ?? "" };
}

function geminiTarget(path: string) {
  const parts = /^(.*\/models\/)([A-Za-z0-9_.-]+|\{model\}|%7[bB]model%7[dD])(?::([^/:]*))?$/.exec(path);
  if (!parts || parts[2] === "." || parts[2] === "..") return;
  const model = parts[2].startsWith("%") ? "%7Bmodel%7D" : parts[2];
  return { path: parts[1] + model + ":generateContent", action: parts[3] };
}

function protocolForPath(path: string, query: string) {
  const target = geminiTarget(path);
  if (target && target.path.toLowerCase() === path.toLowerCase() && !new URLSearchParams(query).has("alt")) return gemini;
  return protocols.find(p => p !== gemini && path.endsWith("/" + p.suffix));
}

export function detectProtocol(raw: string) {
  const endpoint = parseEndpoint(raw);
  return endpoint && protocolForPath(endpoint.path, endpoint.query);
}

export function geminiModelPlaceholder(raw: string) {
  return /(?:\{model\}|%7Bmodel%7D)(?=:generateContent$)/i.exec(raw.split("?", 1)[0]);
}

function draftEndpoint(raw: string) {
  const relative = /^(\/(?!\/)[^?#\\\s]*)?(\?[^#\s]*)?$/.exec(raw);
  if (relative) return { origin: "", path: relative[1] ?? "", query: relative[2] ?? "" };
  // Accept a bare hostname in the picker. Selecting a path completes the URL with HTTPS.
  if (/^(?:localhost|[\w-]+(?:\.[\w-]+)+|\[[\da-f:]+\])(?=[:/?]|$)/i.test(raw)) {
    return parseEndpoint("https://" + raw);
  }
}

export function resolveEndpointUrl(
  rawInput: string,
  api: ApiId,
  singleModelUpstream?: string,
): string | undefined {
  const trimmed = rawInput.trim();
  if (!trimmed) return undefined;
  const parsed = parseEndpoint(trimmed)
    ?? (/^(?:localhost|[\w-]+(?:\.[\w-]+)+|\[[\da-f:]+\])(?=[:/?]|$)/i.test(trimmed)
      ? parseEndpoint("https://" + trimmed)
      : undefined);
  if (!parsed) return undefined;

  const reserveAlt = new URLSearchParams(parsed.query).has("alt");
  if (api === "generate-content" && reserveAlt) return undefined;

  const targetMeta = protocolById(api);
  const current = protocolForPath(parsed.path, parsed.query);
  const cleanGeminiModel = singleModelUpstream?.trim().replace(/^models\//, "");
  const validSingleGeminiModel = Boolean(
    cleanGeminiModel && cleanGeminiModel !== "." && cleanGeminiModel !== ".." && /^[A-Za-z0-9._-]+$/.test(cleanGeminiModel),
  );

  if (current) {
    if (current.id === api) {
      if (api === "generate-content" && singleModelUpstream !== undefined) {
        if (geminiModelPlaceholder(parsed.origin + parsed.path)) {
          if (!validSingleGeminiModel) return undefined;
          return parsed.origin + parsed.path.replace(/(?:\{model\}|%7Bmodel%7D)(?=:generateContent$)/i, cleanGeminiModel!) + parsed.query;
        }
      }
      return parsed.origin + parsed.path + parsed.query;
    }
    const prefix = current === gemini
      ? parsed.path.slice(0, parsed.path.lastIndexOf("/models/"))
      : parsed.path.slice(0, -current.suffix.length - 1);
    const suffix = api === "generate-content" && validSingleGeminiModel
      ? `models/${cleanGeminiModel}:generateContent`
      : targetMeta.suffix;
    if (api === "generate-content" && singleModelUpstream !== undefined && !validSingleGeminiModel) {
      return undefined;
    }
    return parsed.origin + prefix + "/" + suffix + parsed.query;
  }

  const cleanPath = parsed.path.replace(/\/+$/, "");
  const prefix = cleanPath || (api === "generate-content" ? "/v1beta" : "/v1");
  if (api === "generate-content" && singleModelUpstream !== undefined) {
    if (!validSingleGeminiModel) return undefined;
    return `${parsed.origin}${prefix}/models/${cleanGeminiModel}:generateContent${parsed.query}`;
  }
  return `${parsed.origin}${prefix}/${targetMeta.suffix}${parsed.query}`;
}

export function splitSavedEndpoint(savedApiBase: string): { baseUrl: string; api: ApiId } {
  const detected = detectProtocol(savedApiBase);
  const api = detected?.id ?? "chat-completions";
  const parsed = parseEndpoint(savedApiBase);
  if (!parsed || !detected) return { baseUrl: savedApiBase, api };
  const prefix = detected === gemini
    ? parsed.path.slice(0, parsed.path.lastIndexOf("/models/"))
    : parsed.path.slice(0, -detected.suffix.length - 1);
  return {
    baseUrl: prefix ? parsed.origin + prefix + parsed.query : savedApiBase,
    api,
  };
}

export function isValidHeaderName(name: string): boolean {
  return /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(name.trim());
}

export function endpointSuggestions(raw: string, browse = false) {
  const absolute = parseEndpoint(raw);
  const endpoint = absolute ?? draftEndpoint(raw);
  if (!endpoint) return [];
  const option = (name: string, path: string) => ({ name, path, url: endpoint.origin + path + endpoint.query });
  const path = endpoint.path.replace(/\/+$/, "");
  const reserveAlt = new URLSearchParams(endpoint.query).has("alt");
  const available = protocols.filter(p => p !== gemini || !reserveAlt);
  const current = protocolForPath(endpoint.path, endpoint.query);
  if (current) {
    if (!browse) return absolute ? [] : [option(current.name, path)];
    const prefix = current === gemini ? path.slice(0, path.lastIndexOf("/models/")) : path.slice(0, -current.suffix.length - 1);
    return available.map(p => option(p.name, p === current ? path : prefix + "/" + p.suffix));
  }
  const target = geminiTarget(path);
  const directory = endpoint.path.endsWith("/");
  if (target && (!directory || target.action !== undefined)) {
    const action = target.action ?? "";
    if (reserveAlt || !["generateContent", "streamGenerateContent"].some(method => method.startsWith(action))) return [];
    return [option(gemini.name, target.path)];
  }
  let choices = available.map(protocol => ({
    protocol,
    prefix: path || (protocol === gemini ? "/v1beta" : "/v1"),
  }));
  const lastSlash = path.lastIndexOf("/");
  for (const slash of [path.lastIndexOf("/", lastSlash - 1), lastSlash]) {
    if (slash < 0) continue;
    const tail = path.slice(slash + 1);
    const matches = choices.filter(p => p.protocol.suffix.startsWith(tail));
    if (matches.length) {
      const sharingPrefix = browse && !directory ? choices : matches;
      for (const choice of sharingPrefix) choice.prefix = path.slice(0, slash);
      if (!browse && !directory) choices = matches;
      break;
    }
  }
  return choices.map(({ protocol, prefix }) => {
    const fullPath = protocol === gemini && target ? target.path : prefix + "/" + protocol.suffix;
    return option(protocol.name, fullPath);
  });
}

export function maskedEndpoint(value: string, keptQuery = false) {
  const query = value.indexOf("?");
  if (query >= 0) return value.slice(0, query) + "?••••";
  return keptQuery ? value + "?••••" : value;
}

export function authenticationHeader(mode: string, name: string, protocolHeader?: string) {
  if (mode === "bearer") return bearerHeader;
  if (mode === "api-key") return "x-api-key: ••••";
  if (mode === "header") return name.trim() ? name.trim() + ": ••••" : undefined;
  return protocolHeader;
}
