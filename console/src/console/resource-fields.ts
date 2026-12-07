import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";

export function modelName(id: string) {
  const slash = id.indexOf("/");
  return { provider: slash < 0 ? "openlynx" : id.slice(0, slash), name: id.slice(slash + 1) };
}

interface ResourceView {
  title: string;
  subtitle: string;
  columns: [string, string | string[]];
  details: [string, string | string[]][];
}

export function viewResource(kind: ResourceKind, row: Resource, catalog: CatalogProvider[], c: Copy): ResourceView {
  if (kind === "models") {
    const { provider, name } = modelName(row.id);
    const custom = provider === "openlynx";
    const source = custom ? c.custom : catalog.find(p => p.id === provider)?.name ?? provider;
    return { title: name, subtitle: row.id, columns: [source, row.api_base ?? c.inherited],
      details: [[c.configId, row.id], [c.publicName, name], [c.source, source],
        [c.upstreamEndpoint, row.api_base ?? c.inherited], [c.upstreamKey, custom ? c.configured : c.inherited]] };
  }
  if (kind === "providers") {
    const provider = catalog.find(p => p.id === row.id);
    const models = provider?.models ?? [];
    return { title: provider?.name ?? row.id, subtitle: row.id,
      columns: [c.configured, models],
      details: [["ID", row.id], [c.upstreamKey, c.configured], [c.availableModels, models.length ? models : "—"]] };
  }
  if (kind === "mcps") {
    const endpoint = "/mcp/" + encodeURIComponent(row.id);
    const tools = row.allowed_tools ?? [];
    return { title: row.id, subtitle: endpoint, columns: [String(tools.length), row.url ?? "—"],
      details: [[c.serverId, row.id], [c.endpoint, endpoint], [c.upstreamUrl, row.url ?? "—"],
        [c.transport, "Streamable HTTP"], [c.allowedTools, tools], [c.token, row.has_api_key ? c.configured : c.noToken]] };
  }
  return { title: row.id, subtitle: "", columns: [c.modelMcpAccess, c.hidden],
    details: [[c.keyId, row.id], [c.keyAccess, c.modelMcpAccess], [c.clientKey, c.hidden]] };
}
