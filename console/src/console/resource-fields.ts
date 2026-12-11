import type { CatalogModel, CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";

export function modelName(id: string) {
  const slash = id.indexOf("/");
  return { provider: slash < 0 ? "openlynx" : id.slice(0, slash), name: id.slice(slash + 1) };
}

export function publicModelName(row: Pick<Resource, "id" | "alias">) {
  return row.alias?.trim() || modelName(row.id).name;
}

export function isGeneratedCustomId(id: string) {
  return /^openlynx-[0-9a-f]{8}$/.test(id);
}

export function normalizeCatalogModel(entry: string | CatalogModel): CatalogModel {
  return typeof entry === "string" ? { id: entry, type: "chat" } : entry;
}

export function formatContextLimit(tokens?: number): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return (Number.isInteger(m) || Math.abs(m - Math.round(m)) < 0.05 ? Math.round(m) : m.toFixed(1)) + "M";
  }
  if (tokens >= 1_000) {
    return Math.round(tokens / 1_000) + "K";
  }
  return String(tokens);
}

export interface NormalizedCatalogProvider {
  id: string;
  name: string;
  doc?: string;
  key_env?: string;
  models: CatalogModel[];
}

export interface ProviderOption {
  id: string;
  name: string;
  catalog?: NormalizedCatalogProvider;
  credential?: Resource;
  addedModels: string[];
}

export function providerLabel(provider: ProviderOption) {
  return provider.credential?.api_base && !isGeneratedCustomId(provider.id) && provider.name !== provider.id
    ? `${provider.name} (${provider.id})`
    : provider.name;
}

export function providerOptions(catalog: CatalogProvider[], credentials: Resource[], models: Resource[]) {
  const options = new Map<string, ProviderOption>();
  for (const item of catalog) {
    options.set(item.id, {
      id: item.id,
      name: item.name,
      catalog: {
        id: item.id,
        name: item.name,
        doc: item.doc,
        key_env: item.key_env,
        models: item.models.map(normalizeCatalogModel),
      },
      addedModels: [],
    });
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

export function modelCapabilitiesList(model: CatalogModel | undefined, c: Copy): string[] {
  if (!model) return [];
  const tags: string[] = [];
  if (model.type === "embedding") tags.push(c.capEmbedding);
  const ctx = formatContextLimit(model.context);
  if (ctx) tags.push(ctx);
  if (model.reasoning) tags.push(c.capReasoning);
  if (model.vision) tags.push(c.capVision);
  if (model.tools) tags.push(c.capTools);
  return tags;
}

export function viewResource(kind: ResourceKind, row: Resource, providers: ProviderOption[], c: Copy): ResourceView {
  if (kind === "models") {
    const { provider, name } = modelName(row.id);
    const title = publicModelName(row);
    const custom = provider === "openlynx";
    const providerOption = providers.find(p => p.id === provider);
    const source = custom ? c.custom : providerOption?.name ?? provider;
    const catalogModel = providerOption?.catalog?.models.find(m => m.id === name);
    const caps = modelCapabilitiesList(catalogModel, c);
    const details: ResourceView["details"] = [
      [c.publicName, title],
      ...(row.alias && row.alias !== name ? [[c.upstreamModel, name] as [string, string]] : []),
      [c.configId, row.id],
      [c.source, source],
      [c.upstreamEndpoint, row.api_base ?? c.inherited],
      [c.upstreamKey, custom ? c.configured : c.inherited],
    ];
    if (caps.length) details.push([c.capabilities, caps]);
    return { title, subtitle: row.id, columns: [source, row.api_base ?? c.inherited], details };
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
    if (provider?.catalog) {
      details.push([
        c.availableModels,
        provider.catalog.models.length ? provider.catalog.models.map(m => m.id) : "—",
      ]);
    }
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
