import { useMemo, useState, type FormEvent } from "react";
import { KeyRound, Plus, X } from "lucide-react";
import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { ProviderTile } from "./provider-logo";
import { modelName } from "./resource-fields";

function sameOrigin(saved: string | null | undefined, next: string) {
  if (!saved) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

function detectProtocol(url: string): string | null {
  if (/\/messages\b/i.test(url)) return "Anthropic Messages";
  if (/\/responses\b/i.test(url)) return "OpenAI Responses";
  if (/\/embeddings\b/i.test(url)) return "OpenAI Embeddings";
  if (/generateContent/i.test(url)) return "Gemini generateContent";
  if (/\/chat\/completions\b/i.test(url)) return "OpenAI Chat Completions";
  return null;
}

export function ResourceForm({
  kind,
  row,
  rows,
  catalog,
  configuredProviders = [],
  busy,
  c,
  onSave,
  onBatchAddModels,
  onConnectProvider,
  cancel,
}: {
  kind: ResourceKind;
  row?: Resource;
  rows: Resource[];
  catalog: CatalogProvider[];
  configuredProviders?: Resource[];
  busy: boolean;
  c: Copy;
  onSave: (body: object) => void;
  onBatchAddModels?: (ids: string[]) => void;
  onConnectProvider?: (providerId: string, apiKey: string) => Promise<void>;
  cancel: () => void;
}) {
  const available = catalog.filter(p => p.id === row?.id || !rows.some(r => r.id === p.id));
  const [id, setId] = useState(row?.id ?? (kind === "providers" ? available[0]?.id ?? "" : ""));
  const [base, setBase] = useState(row?.api_base ?? "");
  const [secret, setSecret] = useState("");
  const [url, setUrl] = useState(row?.url ?? "");
  const [tools, setTools] = useState(row?.allowed_tools ?? [""]);
  const [removeToken, setRemoveToken] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);

  // Visual catalog picker state (create-model flow)
  const configuredSet = useMemo(() => new Set(configuredProviders.map(p => p.id)), [configuredProviders]);
  const existingModelSet = useMemo(() => new Set(rows.map(r => r.id)), [rows]);
  const sortedCatalog = useMemo(() => {
    const connected = catalog.filter(p => configuredSet.has(p.id));
    const rest = catalog.filter(p => !configuredSet.has(p.id));
    return [...connected, ...rest];
  }, [catalog, configuredSet]);
  const [pickedProvider, setPickedProvider] = useState<string>(() => sortedCatalog[0]?.id ?? "");
  const [providerFilter, setProviderFilter] = useState("");
  const [modelFilter, setModelFilter] = useState("");
  const [selectedModels, setSelectedModels] = useState<string[]>([]);
  const [inlineKey, setInlineKey] = useState("");
  const [connecting, setConnecting] = useState(false);
  const [inlineError, setInlineError] = useState("");

  const activeProviderId = sortedCatalog.some(p => p.id === pickedProvider)
    ? pickedProvider
    : (sortedCatalog[0]?.id ?? "");
  const activeProvider = sortedCatalog.find(p => p.id === activeProviderId);

  const namespace = modelName(id.trim()).provider;
  const custom = kind === "models" && namespace === "openlynx";
  const savedQuery = row?.has_url_query && row.api_base === base.trim();
  const provider = catalog.find(p => p.id === namespace);
  const keepCredential = row?.has_api_key && (kind === "providers" ? row.id === id
    : kind === "mcps" ? sameOrigin(row.url, url) : sameOrigin(row.api_base, base));
  const clearToken = Boolean(keepCredential && removeToken);
  const detected = custom ? detectProtocol(base.trim()) : null;

  function submit(event: FormEvent) {
    event.preventDefault();
    const body: Record<string, unknown> = { id: kind === "keys" ? id : id.trim() };
    if (custom) {
      body.api_base = base.trim();
      if (savedQuery && keepQuery) body.has_url_query = true;
    } else if (kind === "models" && row?.has_api_key) {
      // A model renamed into a provider namespace inherits its credential.
      body.api_key = null;
    }
    if (kind === "mcps") {
      body.url = url.trim();
      body.allowed_tools = tools;
    }
    if (kind === "mcps" && (clearToken || (row?.has_api_key && !keepCredential && !secret))) body.api_key = null;
    else if ((kind === "providers" || kind === "mcps" || custom) && secret) body.api_key = secret;
    onSave(body);
  }

  function togglePickedModel(fullId: string) {
    setSelectedModels(prev => prev.includes(fullId) ? prev.filter(x => x !== fullId) : [...prev, fullId]);
  }

  async function connectInline() {
    if (!activeProvider || !inlineKey.trim() || !onConnectProvider || connecting) return;
    setConnecting(true);
    setInlineError("");
    try {
      await onConnectProvider(activeProvider.id, inlineKey.trim());
      setInlineKey("");
    } catch (cause) {
      setInlineError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setConnecting(false);
    }
  }

  if (kind === "providers" && !available.length) return <p>{c.noProviders}</p>;

  const showCatalogPicker = kind === "models" && !row && sortedCatalog.length > 0 && Boolean(onBatchAddModels);
  const filteredProviders = sortedCatalog.filter(p => {
    const q = providerFilter.trim().toLowerCase();
    return !q || p.name.toLowerCase().includes(q) || p.id.toLowerCase().includes(q);
  });
  const filteredModels = (activeProvider?.models ?? []).filter(m => {
    const q = modelFilter.trim().toLowerCase();
    return !q || m.toLowerCase().includes(q);
  });

  return (
    <>
      {showCatalogPicker && (
        <div className="picker-box">
          <div className="picker-head">
            <span>{c.quickPick}</span>
            <span style={{ fontSize: "11.5px", color: "var(--text-3)", fontWeight: 400 }}>{c.selectModelsHint}</span>
          </div>
          <div className="picker-grid">
            <div className="picker-providers">
              <input
                type="search"
                value={providerFilter}
                placeholder={c.filterProviders}
                aria-label={c.filterProviders}
                onChange={e => setProviderFilter(e.target.value)}
              />
              {filteredProviders.map(item => {
                const countPicked = selectedModels.filter(m => m.startsWith(item.id + "/")).length;
                const isConnected = configuredSet.has(item.id);
                return (
                  <button
                    key={item.id}
                    type="button"
                    className="p-opt"
                    aria-selected={item.id === activeProviderId}
                    onClick={() => { setPickedProvider(item.id); setModelFilter(""); setInlineError(""); }}
                  >
                    <ProviderTile provider={item.id} size="sm" />
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{item.name}</span>
                    {countPicked > 0 ? (
                      <span className="p-badge">{countPicked}</span>
                    ) : isConnected ? (
                      <span className="p-dot" title={c.connectedBadge} />
                    ) : null}
                  </button>
                );
              })}
            </div>
            <div className="picker-models">
              {activeProvider && (
                <>
                  <div className="picker-models-head">
                    <input
                      type="search"
                      value={modelFilter}
                      placeholder={c.filterModels}
                      aria-label={c.filterModels}
                      onChange={e => setModelFilter(e.target.value)}
                    />
                    <span className={"chip " + (configuredSet.has(activeProvider.id) ? "ok" : "warn")}>
                      <i />{configuredSet.has(activeProvider.id) ? c.connectedBadge : c.needsKeyBadge}
                    </span>
                  </div>
                  {!configuredSet.has(activeProvider.id) && onConnectProvider && (
                    <div className="inline-cred">
                      <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                        <KeyRound style={{ width: 13, height: 13 }} />
                        {c.connectProviderInline.replace("{name}", activeProvider.name)}
                      </span>
                      <div className="inline-cred-row">
                        <input
                          type="password"
                          autoComplete="new-password"
                          value={inlineKey}
                          placeholder={c.upstreamKey}
                          aria-label={`${activeProvider.name} ${c.upstreamKey}`}
                          disabled={connecting || busy}
                          onChange={e => setInlineKey(e.target.value)}
                        />
                        <button
                          type="button"
                          className="button sm primary"
                          disabled={!inlineKey.trim() || connecting || busy}
                          onClick={() => void connectInline()}
                        >
                          {c.connectNow}
                        </button>
                      </div>
                      {inlineError && <span style={{ color: "var(--err)" }}>{inlineError}</span>}
                    </div>
                  )}
                  <div className="picker-list">
                    {filteredModels.map(model => {
                      const fullId = activeProvider.id + "/" + model;
                      const added = existingModelSet.has(fullId);
                      const checked = added || selectedModels.includes(fullId);
                      return (
                        <label key={model} className={"m-opt" + (added ? " added" : "")}>
                          <input
                            type="checkbox"
                            disabled={added || busy}
                            checked={checked}
                            onChange={() => togglePickedModel(fullId)}
                          />
                          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{model}</span>
                          {added && <span className="chip">{c.alreadyAdded}</span>}
                        </label>
                      );
                    })}
                  </div>
                </>
              )}
            </div>
          </div>
          {selectedModels.length > 0 && (
            <div className="picker-foot">
              <span style={{ fontSize: "12.5px", color: "var(--text-2)" }}>
                {c.selectedModels.replace("{n}", String(selectedModels.length))}
              </span>
              <button
                type="button"
                className="button sm primary"
                disabled={busy}
                onClick={() => onBatchAddModels?.(selectedModels)}
              >
                <Plus />{c.batchAddModels.replace("{n}", String(selectedModels.length))}
              </button>
            </div>
          )}
        </div>
      )}

      <form onSubmit={submit} autoComplete="off">
        <fieldset className="resource-fields" disabled={busy}>
          {kind === "providers" ? (
            <label>
              {c.provider}
              <select value={id} onChange={e => setId(e.target.value)} required>
                {available.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
              </select>
            </label>
          ) : (
            <div>
              <label>
                {kind === "models" ? c.configId : kind === "mcps" ? c.serverId : c.keyId}
                <input
                  value={id}
                  onChange={e => setId(e.target.value)}
                  required
                  list={kind === "models" && provider ? "model-suggestions" : undefined}
                  spellCheck={false}
                  aria-describedby={kind === "models" ? "config-hint" : undefined}
                />
              </label>
              {kind === "models" && <small id="config-hint">{c.configHint}</small>}
              {kind === "models" && provider && (
                <datalist id="model-suggestions">
                  {provider.models.map(model => (
                    <option key={model} value={provider.id + "/" + model} />
                  ))}
                </datalist>
              )}
            </div>
          )}

          {custom && (
            <div>
              <label>
                {c.upstreamEndpoint}
                <input
                  type="url"
                  required
                  value={base}
                  spellCheck={false}
                  onChange={e => setBase(e.target.value)}
                  aria-describedby="endpoint-hint"
                />
              </label>
              {detected ? (
                <span className="detect-pill"><i />{c.detectedProtocol}: <strong>{detected}</strong></span>
              ) : (
                <small id="endpoint-hint">{c.endpointHint}</small>
              )}
            </div>
          )}

          {custom && savedQuery && (
            <div>
              <label className="checkbox">
                <input type="checkbox" checked={keepQuery} onChange={e => setKeepQuery(e.target.checked)} />
                {c.querySaved}
              </label>
              <small>{c.queryHint}</small>
            </div>
          )}

          {kind === "mcps" && (
            <>
              <label>
                {c.upstreamUrl}
                <input type="url" required value={url} onChange={e => setUrl(e.target.value)} spellCheck={false} />
              </label>
              <fieldset className="tool-fields">
                <legend>{c.allowedTools}</legend>
                {tools.map((name, i) => (
                  <div className="tool-entry" key={i}>
                    <textarea
                      required
                      rows={1}
                      value={name}
                      aria-label={c.toolName.replace("{n}", String(i + 1))}
                      spellCheck={false}
                      onChange={e => setTools(tools.map((old, n) => n === i ? e.target.value : old))}
                    />
                    <button
                      className="icon-button"
                      type="button"
                      disabled={tools.length === 1}
                      aria-label={c.removeTool.replace("{n}", String(i + 1))}
                      onClick={() => setTools(tools.filter((_, n) => n !== i))}
                    >
                      <X />
                    </button>
                  </div>
                ))}
                <button className="button sm" type="button" onClick={() => setTools([...tools, ""])}>
                  <Plus />{c.addTool}
                </button>
              </fieldset>
            </>
          )}

          {(kind === "providers" || kind === "mcps" || custom) && (
            <div>
              <label>
                {kind === "mcps" ? c.token : c.upstreamKey}
                <input
                  type="password"
                  autoComplete="new-password"
                  required={kind !== "mcps" && !keepCredential}
                  disabled={clearToken}
                  value={secret}
                  onChange={e => setSecret(e.target.value)}
                />
              </label>
              {keepCredential ? (
                <small>{c.keepKey}</small>
              ) : row?.has_api_key ? (
                <small>{kind === "mcps" ? c.newDestinationToken : c.newDestinationKey}</small>
              ) : kind === "mcps" ? (
                <small>{c.optionalToken}</small>
              ) : null}
            </div>
          )}

          {kind === "mcps" && keepCredential && (
            <label className="checkbox">
              <input type="checkbox" checked={removeToken} onChange={e => setRemoveToken(e.target.checked)} />
              {c.removeToken}
            </label>
          )}

          <div className="form-actions">
            <button className="button primary" type="submit">{c.save}</button>
            <button className="button" type="button" onClick={cancel}>{c.cancel}</button>
          </div>
        </fieldset>
      </form>
    </>
  );
}
