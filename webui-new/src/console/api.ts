export type Kind = "llm" | "mcp";
export type Filter = Kind | "all";

export interface RequestLog {
  id: number;
  timestamp_ms: number;
  duration_ms: number;
  kind: Kind;
  status: number;
  outcome: string;
  model: string | null;
  protocol: string | null;
  usage_state: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  total_tokens: number | null;
  service: string | null;
  method: string | null;
  tool: string | null;
}

interface Summary {
  requests: number;
  requests_with_usage: number;
  total_tokens: number | null;
}

export type ResourceKind = "models" | "providers" | "mcps" | "keys";
export interface Resource {
  id: string;
  api_base?: string | null;
  has_api_key?: boolean;
  has_url_query?: boolean;
  url?: string;
  allowed_tools?: string[];
}
export interface CatalogProvider { id: string; name: string; models: string[] }
export interface IssuedKey { id: string; key: string }
interface Settings { log_retention_days: number }

async function send(path: string, init: RequestInit) {
  const response = await fetch("/console/api/v1/" + path, {
    ...init, headers: { Accept: "application/json", ...(init.body ? { "Content-Type": "application/json" } : {}) }, cache: "no-store",
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw new Error(body?.error?.message ?? body?.error?.code ?? ("HTTP " + response.status));
  }
  return response;
}

async function api<T>(path: string, init: RequestInit): Promise<T> {
  return (await send(path, init)).json();
}

function read<T>(path: string, signal: AbortSignal) {
  return api<T>(path, { signal });
}

export function listResources(kind: ResourceKind, signal: AbortSignal) {
  return read<Resource[]>(kind, signal);
}

export function getCatalog(signal: AbortSignal) {
  return read<CatalogProvider[]>("provider-catalog", signal);
}

export function getClaimStatus(signal: AbortSignal) {
  return read<{ id: string | null }>("bootstrap-key", signal);
}

export function claimKey() {
  return api<IssuedKey>("bootstrap-key", { method: "POST" });
}

export function saveResource(kind: ResourceKind, previous: string | undefined, body: object) {
  const path = previous === undefined ? kind : kind + "/" + encodeURIComponent(previous);
  return api<Resource & { key?: string }>(path, {
    method: previous === undefined ? "POST" : "PUT", body: JSON.stringify(body),
  });
}

export async function deleteResource(kind: ResourceKind, id: string) {
  await send(kind + "/" + encodeURIComponent(id), { method: "DELETE" });
}

export function getSettings(signal: AbortSignal) {
  return read<Settings>("settings", signal);
}

export function saveSettings(days: number) {
  return api<Settings>("settings", { method: "PUT", body: JSON.stringify({ log_retention_days: days }) });
}

export async function getResources(signal: AbortSignal) {
  const [models, servers, keys] = await Promise.all(
    ["models", "mcps", "keys"].map(path => read<Resource[]>(path, signal)),
  );
  return { models: models.length, servers: servers.map(row => row.id), keys: keys.length };
}

export function getLogs(kind: Filter, limit: number, before: number | undefined, signal: AbortSignal) {
  const params = new URLSearchParams({ limit: String(limit) });
  if (kind !== "all") params.set("kind", kind);
  if (before !== undefined) params.set("before", String(before));
  return read<RequestLog[]>("logs?" + params, signal);
}

export async function getActivity(signal: AbortSignal) {
  const [summary, settings, recent] = await Promise.all([
    read<Summary>("logs/summary", signal),
    getSettings(signal),
    getLogs("all", 4, undefined, signal),
  ]);
  return { summary, days: settings.log_retention_days, recent };
}
