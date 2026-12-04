import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";

export function modelName(id: string) {
  const slash = id.indexOf("/");
  return { provider: slash < 0 ? "openlynx" : id.slice(0, slash), name: id.slice(slash + 1) };
}

export function viewResource(kind: ResourceKind, row: Resource, catalog: CatalogProvider[], c: Copy) {
  if (kind === "models") {
    const { provider, name } = modelName(row.id);
    const custom = provider === "openlynx";
    const source = custom ? c.custom : catalog.find(p => p.id === provider)?.name ?? provider;
    return { title: name, subtitle: row.id, columns: [source, row.api_base ?? c.inherited],
      details: [[c.configId, row.id], [c.publicName, name], [c.source, source],
        ...(row.api_base ? [[c.upstreamEndpoint, row.api_base]] : []), [c.upstreamKey, custom ? c.configured : c.inherited]] };
  }
  if (kind === "providers") {
    const provider = catalog.find(p => p.id === row.id);
    return { title: provider?.name ?? row.id, subtitle: row.id,
      columns: [c.configured, provider?.models.join(", ") ?? "—"],
      details: [["ID", row.id], [c.upstreamKey, c.configured], [c.availableModels, provider?.models.join(", ") ?? "—"]] };
  }
  return { title: row.id, subtitle: "", columns: [c.modelMcpAccess, c.hidden],
    details: [[c.keyId, row.id], [c.keyAccess, c.modelMcpAccess], [c.clientKey, c.hidden]] };
}
