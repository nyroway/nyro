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

interface Resource { id: string }

async function read<T>(path: string, signal: AbortSignal): Promise<T> {
  const response = await fetch("/console/api/v1/" + path, {
    signal, headers: { Accept: "application/json" }, cache: "no-store",
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw new Error(body?.error?.message ?? body?.error?.code ?? ("HTTP " + response.status));
  }
  return response.json();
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
    read<{ log_retention_days: number }>("settings", signal),
    getLogs("all", 4, undefined, signal),
  ]);
  return { summary, days: settings.log_retention_days, recent };
}
