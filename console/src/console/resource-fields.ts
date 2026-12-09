import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";

export function modelName(id: string) {
  const slash = id.indexOf("/");
  return { provider: slash < 0 ? "openlynx" : id.slice(0, slash), name: id.slice(slash + 1) };
}

export interface ProviderOption {
  id: string;
  name: string;
  catalog?: CatalogProvider;
  credential?: Resource;
  addedModels: string[];
}

export function providerLabel(provider: ProviderOption) {
  return provider.credential?.api_base && provider.name !== provider.id ? `${provider.name} (${provider.id})` : provider.name;
}

export function providerOptions(catalog: CatalogProvider[], credentials: Resource[], models: Resource[]) {
  const options = new Map<string, ProviderOption>();
  for (const item of catalog) {
    options.set(item.id, { id: item.id, name: item.name, catalog: item, addedModels: [] });
  }
  for (const credential of credentials) {
    const option = options.get(credential.id);
    if (option) option.credential = credential;
    else {
      const name = (credential.api_base && credential.name?.trim()) || credential.id;
      options.set(credential.id, { id: credential.id, name, credential, addedModels: [] });
    }
  }
  for (const model of models) {
    const { provider, name } = modelName(model.id);
    options.get(provider)?.addedModels.push(name);
  }
  return [...options.values()].sort((a, b) => Number(Boolean(b.credential)) - Number(Boolean(a.credential)));
}

interface ResourceView {
  title: string;
  subtitle: string;
  columns: [string, string | string[]];
  details: [string, string | string[]][];
}

export function viewResource(kind: ResourceKind, row: Resource, providers: ProviderOption[], c: Copy): ResourceView {
  if (kind === "models") {
    const { provider, name } = modelName(row.id);
    const custom = provider === "openlynx";
    const source = custom ? c.custom : providers.find(p => p.id === provider)?.name ?? provider;
    return { title: name, subtitle: row.id, columns: [source, row.api_base ?? c.inherited],
      details: [[c.configId, row.id], [c.publicName, name], [c.source, source],
        [c.upstreamEndpoint, row.api_base ?? c.inherited], [c.upstreamKey, custom ? c.configured : c.inherited]] };
  }
  if (kind === "providers") {
    const provider = providers.find(p => p.id === row.id);
    const added = provider?.addedModels ?? [];
    const details: ResourceView["details"] = [[c.providerId, row.id]];
    if (row.api_base) {
      const auth = row.auth;
      const method = auth?.type === "header" ? auth.name : auth?.type === "bearer" ? c.bearer : c.protocolDefault;
      details.push([c.upstreamEndpoint, row.api_base], [c.authentication, method]);
    }
    details.push([c.upstreamKey, c.configured], [c.addedModels, added.length ? added : c.modelsAdded(0)]);
    if (provider?.catalog) details.push([c.availableModels, provider.catalog.models.length ? provider.catalog.models : "—"]);
    return { title: provider?.name ?? row.id, subtitle: row.id, columns: [c.configured, added], details };
  }
  if (kind === "mcps") {
    const endpoint = "/mcp/" + encodeURIComponent(row.id);
    const tools = row.allowed_tools ?? [];
    return { title: row.id, subtitle: endpoint, columns: [String(tools.length), row.url ?? "—"],
      details: [[c.serverId, row.id], [c.endpoint, endpoint], [c.upstreamUrl, row.url ?? "—"],
        [c.transport, "Streamable HTTP"], [c.allowedTools, tools], [c.token, row.has_api_key ? c.configured : c.noToken]] };
  }
  return { title: row.id, subtitle: "", columns: [c.gatewayApis, c.hidden],
    details: [[c.keyId, row.id], [c.keyAccess, c.gatewayApis], [c.clientKey, c.hidden]] };
}
