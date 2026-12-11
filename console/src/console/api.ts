export interface RequestLog {
  id: number;
  timestamp_ms: number;
  duration_ms: number;
  kind: "llm";
  status: number;
  outcome: string;
  model: string | null;
  protocol: string | null;
  usage_state: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  total_tokens: number | null;
}

interface Summary {
  requests: number;
  requests_with_usage: number;
  total_tokens: number | null;
}

export type ResourceKind = "models" | "providers" | "mcps" | "keys";
export type ProviderAuth = { type: "bearer" } | { type: "header"; name: string };
export type ApiId =
  | "chat-completions"
  | "responses"
  | "messages"
  | "generate-content"
  | "embeddings";

export interface Resource {
  id: string;
  alias?: string | null;
  name?: string | null;
  api_base?: string | null;
  auth?: ProviderAuth | null;
  has_api_key?: boolean;
  has_url_query?: boolean;
  url?: string;
  allowed_tools?: string[];
}

export interface CatalogModel {
  id: string;
  type?: "chat" | "embedding";
  apis?: ApiId[];
  context?: number;
  output?: number;
  reasoning?: boolean;
  tools?: boolean;
  vision?: boolean;
}

export interface CatalogProvider {
  id: string;
  name: string;
  doc?: string;
  key_env?: string;
  models: (CatalogModel | string)[];
}
interface Settings { log_retention_days: number }
export interface Session { password_set: boolean; authenticated: boolean }

export const loginRequiredEvent = "openlynx:login-required";

export class ConsoleApiError extends Error {
  constructor(readonly status: number, readonly code: string | undefined, message: string) {
    super(message);
  }
}

async function send(path: string, init: RequestInit) {
  const response = await fetch("/console/api/v1/" + path, {
    ...init, headers: { Accept: "application/json", ...(init.body ? { "Content-Type": "application/json" } : {}) }, cache: "no-store",
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    const code = body?.error?.code;
    if (response.status === 401 && code === "login_required" && !init.signal?.aborted) {
      window.dispatchEvent(new Event(loginRequiredEvent));
    }
    throw new ConsoleApiError(response.status, code, body?.error?.message ?? code ?? ("HTTP " + response.status));
  }
  return response;
}

async function api<T>(path: string, init: RequestInit): Promise<T> {
  return (await send(path, init)).json();
}

function read<T>(path: string, signal: AbortSignal) {
  return api<T>(path, { signal });
}

export function getSession(signal: AbortSignal) {
  return read<Session>("session", signal);
}

export function signIn(password: string) {
  return api<Session>("session", { method: "POST", body: JSON.stringify({ password }) });
}

export async function signOut() {
  await send("session", { method: "DELETE" });
}

export async function savePassword(newPassword: string, currentPassword?: string) {
  await send("password", { method: "PUT", body: JSON.stringify({ new_password: newPassword, current_password: currentPassword }) });
}

export async function clearPassword(currentPassword: string) {
  await send("password/clear", { method: "POST", body: JSON.stringify({ current_password: currentPassword }) });
}

export function listResources(kind: ResourceKind, signal: AbortSignal) {
  return read<Resource[]>(kind, signal);
}

export const catalogKey = ["console", "catalog"] as const;

export function getCatalog(signal: AbortSignal) {
  return read<CatalogProvider[]>("provider-catalog", signal);
}

export function refreshCatalog() {
  return api<CatalogProvider[]>("provider-catalog/refresh", { method: "POST" });
}

export async function getKeySecret(id: string, signal: AbortSignal) {
  const result = await api<{ key: string }>("key-secret", { method: "POST", body: JSON.stringify({ id }), signal });
  return result.key;
}

export function saveResource(kind: ResourceKind, previous: string | undefined, body: object) {
  const path = previous === undefined ? kind : kind + "/" + encodeURIComponent(previous);
  return api<Resource>(path, {
    method: previous === undefined ? "POST" : "PUT", body: JSON.stringify(body),
  });
}

export async function deleteResource(kind: ResourceKind, id: string) {
  await send(kind + "/" + encodeURIComponent(id), { method: "DELETE" });
}

export function getSettings(signal: AbortSignal) {
  return read<Settings>("settings", signal);
}

export function getVersion(signal: AbortSignal) {
  return read<{ version: string }>("version", signal);
}

export function saveSettings(days: number) {
  return api<Settings>("settings", { method: "PUT", body: JSON.stringify({ log_retention_days: days }) });
}

export async function getResources(signal: AbortSignal) {
  const [models, providers, keys] = await Promise.all(
    ["models", "providers", "keys"].map(path => read<Resource[]>(path, signal)),
  );
  const first = models[0];
  const firstPublic = first ? (first.alias ?? (first.id.includes("/") ? first.id.slice(first.id.indexOf("/") + 1) : first.id)) : null;
  return {
    models: models.length,
    firstModel: firstPublic,
    providers: providers.length,
    keys: keys.length,
  };
}

export function getLogs(limit: number, before: number | undefined, signal: AbortSignal) {
  const params = new URLSearchParams({ kind: "llm", limit: String(limit) });
  if (before !== undefined) params.set("before", String(before));
  return read<RequestLog[]>("logs?" + params, signal);
}

export async function getActivity(signal: AbortSignal) {
  const [summary, settings, recent] = await Promise.all([
    read<Summary>("logs/summary?kind=llm", signal),
    getSettings(signal),
    getLogs(4, undefined, signal),
  ]);
  return { summary, days: settings.log_retention_days, recent };
}
