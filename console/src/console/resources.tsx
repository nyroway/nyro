import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient, type UseMutationResult } from "@tanstack/react-query";
import {
  Building2, Check, ChevronRight, Copy as CopyIcon, ExternalLink, Grid2X2, KeyRound, Plug, Plus, RefreshCw, Search,
} from "lucide-react";
import { NavLink } from "react-router-dom";
import {
  catalogKey, ConsoleApiError, deleteResource, getCatalog, getKeySecret, listResources, saveResource,
  type CatalogProvider, type Resource, type ResourceKind,
} from "./api";
import type { Copy } from "./copy";
import { AddModels, type SelectedModelItem } from "./add-models";
import { Dialog, type DialogLayout } from "./dialog";
import { LlmSnippetBox } from "./llm-snippet";
import { ProviderCards } from "./provider-cards";
import { ProviderKeyForm } from "./provider-key-form";
import { ProviderTile } from "./provider-logo";
import { QueryError } from "./request-logs";
import { isGeneratedCustomId, modelName, providerOptions, viewResource, type ProviderOption } from "./resource-fields";
import { ResourceForm } from "./resource-form";
import { useToast } from "./toast-context";

type Selection =
  | { mode: "create" }
  | { mode: "addModels"; providerId?: string }
  | { mode: "connect"; provider: ProviderOption }
  | { mode: "detail" | "edit" | "delete" | "rotate"; row: Resource }
  | { mode: "copy"; row: Resource; secret: string };

async function copyClientKey(id: string, signal: AbortSignal) {
  const contents = getKeySecret(id, signal).then(key => new Blob([key], { type: "text/plain" }));
  try {
    const clipboard = navigator.clipboard;
    if (typeof clipboard?.write === "function" && typeof ClipboardItem !== "undefined") {
      // Start the write during the click so browsers retain user activation while the key loads.
      await Promise.all([contents, clipboard.write([new ClipboardItem({ "text/plain": contents })])]);
    } else {
      const key = await (await contents).text();
      signal.throwIfAborted();
      await clipboard.writeText(key);
    }
  } catch {
    return (await contents).text();
  }
}

export function Resources({ kind, c, catalogRefresh }: {
  kind: ResourceKind; c: Copy; catalogRefresh: UseMutationResult<CatalogProvider[], Error, void>;
}) {
  const [search, setSearch] = useState("");
  const [selection, select] = useState<Selection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [namePreview, setNamePreview] = useState("");
  const activeCopy = useRef<AbortController | null>(null);
  useEffect(() => () => activeCopy.current?.abort(), []);
  const [copied, setCopied] = useState<string | null>(null);
  const [copiedModel, setCopiedModel] = useState<string | null>(null);
  useEffect(() => {
    if (copied === null) return;
    const timer = window.setTimeout(() => setCopied(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  useEffect(() => {
    if (copiedModel === null) return;
    const timer = window.setTimeout(() => setCopiedModel(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copiedModel]);

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({ queryKey: ["console", "list", kind], queryFn: ({ signal }) => listResources(kind, signal) });
  const modelSection = kind === "models" || kind === "providers";
  const catalog = useQuery({ queryKey: catalogKey, queryFn: ({ signal }) => getCatalog(signal), enabled: modelSection });
  const relatedKind = kind === "providers" ? "models" : "providers";
  const related = useQuery({
    queryKey: ["console", "list", relatedKind],
    queryFn: ({ signal }) => listResources(relatedKind, signal),
    enabled: modelSection,
  });

  const config = {
    models: { title: c.models, description: c.modelsIntro, add: c.addModels, icon: Grid2X2, headers: [c.publicName, c.source, c.upstreamEndpoint] },
    providers: { title: c.providers, description: c.providersIntro, add: c.addProvider, icon: Building2, headers: [c.provider, c.upstreamKey, c.availableModels] },
    mcps: { title: c.mcpServers, description: c.mcpIntro, add: c.addServer, icon: Plug, headers: [c.server, c.allowedTools, c.upstreamUrl] },
    keys: { title: c.keys, description: c.keysIntro, add: c.addKey, icon: KeyRound, headers: [c.keyId, c.keyAccess, c.clientKey] },
  }[kind];

  const rows = list.data ?? [];
  const models = kind === "models" ? rows : related.data ?? [];
  const credentials = kind === "providers" ? rows : related.data ?? [];
  const providers = modelSection ? providerOptions(catalog.data ?? [], credentials, models) : [];
  const term = search.trim().toLowerCase();
  const entries = kind === "providers" ? [] : rows
    .map(row => ({ row, view: viewResource(kind, row, providers, c) }))
    .filter(({ row, view }) => !term || [row.id, row.alias ?? "", view.title, ...view.columns].flat().some(value => value.toLowerCase().includes(term)));
  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource(kind, row, providers, c);
  const customProviderForm = kind === "providers" && (selection?.mode === "create" || (selection?.mode === "edit" && Boolean(row?.api_base)));
  const queries = modelSection ? [list, related] : [list];
  const ready = queries.every(query => query.data !== undefined);
  const failed = queries.find(query => query.isError);
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

  function open(next: Selection | null) {
    activeCopy.current?.abort();
    setError("");
    setNamePreview("");
    select(next);
  }

  async function copyKey(targetRow: Resource) {
    activeCopy.current?.abort();
    const request = new AbortController();
    activeCopy.current = request;
    setCopied(null);
    setError("");
    try {
      const manual = await copyClientKey(targetRow.id, request.signal);
      if (request.signal.aborted) return;
      if (manual === undefined) {
        setCopied(targetRow.id);
        notify(c.copied);
      } else {
        select({ mode: "copy", row: targetRow, secret: manual });
      }
    } catch (cause) {
      if (!request.signal.aborted) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (activeCopy.current === request) activeCopy.current = null;
    }
  }

  async function write(operation: () => Promise<Resource | void>, toastMessage?: string, closeOnSave = true) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      setCopied(null);
      if (closeOnSave) select(null);
      if (toastMessage) notify(toastMessage);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  async function createResource(targetKind: "providers" | "models", body: object) {
    const added = await saveResource(targetKind, undefined, body);
    const queryKey = ["console", "list", targetKind];
    await client.cancelQueries({ queryKey, exact: true });
    client.setQueryData<Resource[]>(queryKey, current => [...(current ?? []).filter(r => r.id !== added.id), added]);
    return added;
  }

  function addProvider(body: object) {
    return write(async () => {
      const provider = await createResource("providers", body);
      open({ mode: "addModels", providerId: provider.id });
    }, c.saved, false);
  }

  function connectProvider(id: string, api_key: string) {
    return write(() => createResource("providers", { id, api_key }), undefined, false);
  }

  async function batchAddModels(items: SelectedModelItem[]) {
    if (!items.length) return;
    await write(async () => {
      for (const item of items) {
        const body = item.alias ? { id: item.id, alias: item.alias } : { id: item.id };
        await createResource("models", body);
      }
    }, c.saved);
  }

  function renderIcon(itemRow: Resource) {
    if (kind === "mcps") {
      return <ProviderTile provider={`${itemRow.id} ${itemRow.url ?? ""}`} kind="mcp" />;
    }
    return <span className="tile" aria-hidden="true"><KeyRound /></span>;
  }

  // Group models by provider namespace for structured workstation view
  const modelGroups = kind === "models"
    ? Array.from(entries.reduce((map, entry) => {
      const ns = modelName(entry.row.id).provider;
      const bucket = map.get(ns) ?? [];
      bucket.push(entry);
      map.set(ns, bucket);
      return map;
    }, new Map<string, typeof entries>()).entries())
    : [];

  const dialogLayout: DialogLayout = selection?.mode === "addModels"
    ? "picker"
    : selection?.mode === "connect"
      || selection?.mode === "delete"
      || selection?.mode === "rotate"
      || selection?.mode === "copy"
      || (kind === "keys" && (selection?.mode === "create" || selection?.mode === "edit" || selection?.mode === "detail"))
      || (kind === "providers" && selection?.mode === "edit" && !customProviderForm)
      ? "compact"
      : "default";

  const formHandlesError = Boolean(
    selection && (selection.mode === "addModels" || selection.mode === "create" || selection.mode === "edit"),
  );

  const selectedProviderCatalog = kind === "providers" && row
    ? providers.find(p => p.id === row.id)?.catalog
    : undefined;

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{config.title}</h1>
          <p>{config.description}</p>
        </div>
        <div className="actions">
          {modelSection && (
            <button
              type="button"
              className="button"
              disabled={catalogRefresh.isPending}
              onClick={() => catalogRefresh.mutate()}
            >
              <RefreshCw className={catalogRefresh.isPending ? "spin" : undefined} />
              {catalogRefresh.isPending ? c.refreshingCatalog : c.refreshCatalog}
            </button>
          )}
          {kind === "providers" && (
            <button type="button" className="button" disabled={!ready || busy} onClick={() => open({ mode: "addModels" })}>
              <Grid2X2 aria-hidden="true" />{c.addModels}
            </button>
          )}
          <button
            type="button"
            className="button primary"
            disabled={!ready || busy}
            onClick={() => open({ mode: kind === "models" ? "addModels" : "create" })}
          >
            <Plus />{config.add}
          </button>
        </div>
      </header>

      {modelSection && (
        <nav className="resource-tabs" aria-label={c.modelViews}>
          <NavLink to="/models" end>{c.models}</NavLink>
          <NavLink to="/models/providers">{c.providers}</NavLink>
        </nav>
      )}

      <div className="toolbar">
        <label className="list-search">
          <Search />
          <input
            type="search"
            aria-label={c.searchEntries}
            placeholder={c.searchEntries}
            value={search}
            onChange={e => setSearch(e.target.value)}
          />
        </label>
        {modelSection && (
          <span role="status" className="toolbar-status">{catalogRefresh.isSuccess && c.catalogRefreshed}</span>
        )}
        {modelSection && catalogRefresh.isError && (
          <span role="alert" className="form-error" style={{ marginTop: 0 }}>
            {catalogRefresh.error instanceof ConsoleApiError && catalogRefresh.error.code === "catalog_refresh_in_progress"
              ? c.catalogRefreshInProgress
              : c.catalogRefreshFailed}
          </span>
        )}
      </div>

      {error && !selection && <p role="alert" className="form-error" style={{ marginBottom: 14 }}>{error}</p>}
      {modelSection && catalog.isError && <QueryError error={catalog.error} retry={() => void catalog.refetch()} c={c} />}

      {failed?.error ? (
        <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} />
      ) : !ready || (kind === "providers" && !providers.length && catalog.isPending) ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : kind === "providers" ? (
        <ProviderCards
          providers={providers}
          term={term}
          c={c}
          onConnect={provider => open({ mode: "connect", provider })}
          onBrowse={providerId => open({ mode: "addModels", providerId })}
          onManage={targetRow => open({ mode: "detail", row: targetRow })}
        />
      ) : kind === "models" && entries.length > 0 ? (
        <div className="group-stack">
          {modelGroups.map(([ns, groupEntries]) => {
            const isCustom = ns === "openlynx";
            const providerInfo = providers.find(p => p.id === ns);
            const groupTitle = isCustom ? c.noModelsInGroup : (providerInfo?.name ?? ns);
            const credential = providerInfo?.credential;
            const showNsSubtitle = Boolean(credential?.api_base && !isGeneratedCustomId(ns) && groupTitle !== ns);
            return (
              <div key={ns} className="group-card">
                <div className="group-head">
                  <ProviderTile
                    provider={credential?.api_base ? groupTitle : ns}
                    kind={isCustom || credential?.api_base ? "custom" : "model"}
                  />
                  <div>
                    <h2>{groupTitle}</h2>
                    <small>
                      {(groupEntries.length === 1 ? c.modelCountOne : c.modelsCount).replace("{n}", String(groupEntries.length))}
                      {showNsSubtitle && ` · ${ns}`}
                    </small>
                  </div>
                  <div className="group-right">
                    {!isCustom && (
                      <span className={"chip " + (credential ? "ok" : "warn")}>
                        <i />{credential ? c.configured : c.needsKeyBadge}
                      </span>
                    )}
                    {!isCustom && (
                      <button
                        type="button"
                        className="icon-button sm"
                        aria-label={c.addModelsFor(groupTitle)}
                        title={c.addModelsFor(groupTitle)}
                        onClick={() => open({ mode: "addModels", providerId: ns })}
                      >
                        <Plus />
                      </button>
                    )}
                  </div>
                </div>
                <div className="table-scroll">
                  <table>
                    <thead>
                      <tr>
                        <th>{c.publicName}</th>
                        <th className="secondary-col">{c.configId}</th>
                        <th className="optional-col">{c.upstreamEndpoint}</th>
                        <th><span className="visually-hidden">{c.details}</span></th>
                      </tr>
                    </thead>
                    <tbody>
                      {groupEntries.map(({ row: itemRow, view }) => {
                        const upstream = modelName(itemRow.id).name;
                        const hasAlias = Boolean(itemRow.alias && itemRow.alias !== upstream);
                        return (
                          <tr key={itemRow.id} onClick={() => open({ mode: "detail", row: itemRow })}>
                            <td>
                              <div className="cell-inline">
                                <button
                                  type="button"
                                  className="target"
                                  aria-label={view.title}
                                  onClick={e => { e.stopPropagation(); open({ mode: "detail", row: itemRow }); }}
                                >
                                  <span>
                                    <strong className="mono">{view.title}</strong>
                                    {hasAlias && <small>→ {upstream}</small>}
                                  </span>
                                </button>
                                <button
                                  type="button"
                                  className="icon-button sm row-copy"
                                  aria-label={c.copyName}
                                  title={c.copyName}
                                  onClick={e => {
                                    e.stopPropagation();
                                    navigator.clipboard?.writeText(view.title).then(() => {
                                      setCopiedModel(itemRow.id);
                                      notify(c.copiedModel);
                                    }).catch(() => {});
                                  }}
                                >
                                  {copiedModel === itemRow.id ? <Check /> : <CopyIcon />}
                                </button>
                              </div>
                            </td>
                            <td className="secondary-col">
                              <span className="mono" style={{ color: "var(--text-3)", fontSize: "12.5px" }}>{itemRow.id}</span>
                            </td>
                            <td className="optional-col">
                              <span className="mono" style={{ color: "var(--text-2)", fontSize: "12.5px" }}>
                                {typeof view.columns[1] === "string" ? view.columns[1] : "—"}
                              </span>
                            </td>
                            <td><ChevronRight aria-hidden="true" /></td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              </div>
            );
          })}
        </div>
      ) : (
        <div className="panel">
          {entries.length ? (
            <div className="table-scroll">
              <table>
                <thead>
                  <tr>
                    {config.headers.map((header, index) => (
                      <th key={header} className={index === (kind === "keys" ? 1 : 2) ? "optional-col" : undefined}>
                        {header}
                      </th>
                    ))}
                    <th><span className="visually-hidden">{c.details}</span></th>
                  </tr>
                </thead>
                <tbody>
                  {entries.map(({ row: itemRow, view }) => (
                    <tr key={itemRow.id} onClick={() => open({ mode: "detail", row: itemRow })}>
                      <td>
                        <button
                          type="button"
                          className="target"
                          aria-label={view.title}
                          onClick={e => { e.stopPropagation(); open({ mode: "detail", row: itemRow }); }}
                        >
                          {renderIcon(itemRow)}
                          <span>
                            <strong className="mono">{view.title}</strong>
                            {view.subtitle && <small>{view.subtitle}</small>}
                          </span>
                        </button>
                      </td>
                      <td className={kind === "keys" ? "optional-col" : undefined}>
                        {kind === "mcps" ? (
                          <span className="chip mono">{c.toolsCount.replace("{n}", view.columns[0])}</span>
                        ) : (
                          <span className="chip">{view.columns[0]}</span>
                        )}
                      </td>
                      {kind === "keys" ? (
                        <td>
                          <div className="client-key-cell">
                            <span className="key-mask" aria-label={c.hidden}>••••••••</span>
                            <button
                              type="button"
                              className="button sm"
                              onClick={e => { e.stopPropagation(); void copyKey(itemRow); }}
                            >
                              {copied === itemRow.id ? <Check /> : <CopyIcon />}
                              <span aria-live="polite">{copied === itemRow.id ? c.copied : c.copyKey}</span>
                            </button>
                          </div>
                        </td>
                      ) : (
                        <td className="optional-col">
                          <span className="mono" style={{ color: "var(--text-2)", fontSize: "12.5px" }}>{view.columns[1]}</span>
                        </td>
                      )}
                      <td><ChevronRight aria-hidden="true" /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="feedback">
              <config.icon />
              <strong>{term ? c.noResults : c.noResources}</strong>
              {term ? (
                <button type="button" className="button sm" onClick={() => setSearch("")}>{c.clearSearch}</button>
              ) : kind === "models" ? (
                <button type="button" className="button primary sm" onClick={() => open({ mode: "addModels" })}>
                  <Plus />{c.addModels}
                </button>
              ) : null}
            </div>
          )}
        </div>
      )}

      {selection && (
        <Dialog
          key={dialogLayout}
          layout={dialogLayout}
          icon={
            selection.mode === "connect"
              ? <ProviderTile provider={selection.provider.id} />
              : customProviderForm
                ? <ProviderTile provider={namePreview || row?.name || row?.id} kind="custom" />
                : undefined
          }
          title={
            selection.mode === "connect" ? c.connectTitle(selection.provider.name) :
            selection.mode === "addModels" ? c.addModels :
            selection.mode === "delete" ? c.confirmDelete :
            selection.mode === "rotate" ? c.rotateTitle :
            selection.mode === "copy" ? c.copyKey :
            selection.mode === "create" ? config.add :
            customProviderForm && detail ? c.editProvider(detail.title) :
            detail?.title ?? config.title
          }
          closeLabel={c.close}
          busy={busy}
          onClose={() => open(null)}
        >
          {selection.mode === "connect" && (
            credentials.some(credential => credential.id === selection.provider.id) ? (
              <>
                <p className="saved-provider-key" role="status"><Check aria-hidden="true" />{c.keySaved}</p>
                <footer className="modal-footer">
                  <button type="button" className="button" onClick={() => open(null)}>{c.done}</button>
                  <button type="button" className="button primary" autoFocus onClick={() => open({ mode: "addModels", providerId: selection.provider.id })}>
                    {c.addModels}
                  </button>
                </footer>
              </>
            ) : (
              <>
                {selection.provider.catalog?.doc && (
                  <div className="modal-doc-row">
                    <a className="doc-link" href={selection.provider.catalog.doc} target="_blank" rel="noreferrer">
                      {c.documentation}<ExternalLink size={12} aria-hidden="true" />
                    </a>
                  </div>
                )}
                <ProviderKeyForm c={c} busy={busy} onSave={key => void connectProvider(selection.provider.id, key)} onCancel={() => open(null)} />
              </>
            )
          )}
          {selection.mode === "addModels" && (
            <AddModels
              providers={providers}
              models={models}
              initialProviderId={selection.providerId}
              c={c}
              busy={busy}
              error={error}
              onConnect={connectProvider}
              onAdd={batchAddModels}
              onCancel={() => open(null)}
              onClearError={() => setError("")}
              onCustom={body => void write(() => createResource("models", body), c.saved)}
            />
          )}
          {selection.mode === "copy" && (
            <>
              <strong className="mono">{selection.row.id}</strong>
              <p style={{ color: "var(--text-2)" }}>{c.manualKey}</p>
              <output aria-label={c.clientKey} className="key-secret" tabIndex={0}>{selection.secret}</output>
              <div className="form-actions">
                <button type="button" className="button primary" onClick={() => open(null)}>{c.done}</button>
              </div>
            </>
          )}

          {(selection.mode === "create" || selection.mode === "edit") && (
            <ResourceForm
              kind={kind}
              row={row}
              providers={providers}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onNamePreview={customProviderForm ? setNamePreview : undefined}
              onSave={kind === "providers" && selection.mode === "create" ? addProvider : body => void write(() => saveResource(kind, row?.id, body), c.saved)}
            />
          )}

          {selection.mode === "detail" && detail && (
            <>
              <dl>
                {detail.details.map(([name, value]) => (
                  <div key={name}>
                    <dt>{name}</dt>
                    <dd>
                      {Array.isArray(value) ? (
                        <ul
                          className={kind === "providers" ? "model-names" : "tool-names"}
                          aria-label={name}
                          tabIndex={kind === "providers" ? 0 : undefined}
                        >
                          {value.map(item => <li key={item}>{item}</li>)}
                        </ul>
                      ) : value}
                    </dd>
                  </div>
                ))}
              </dl>

              {selectedProviderCatalog?.doc && (
                <a className="doc-link" href={selectedProviderCatalog.doc} target="_blank" rel="noreferrer">
                  {c.documentation}<ExternalLink size={12} aria-hidden="true" />
                </a>
              )}

              {kind === "models" && (
                <LlmSnippetBox origin={origin} model={detail.title} c={c} tabs={["cURL", "Python"]} />
              )}

              {kind === "mcps" && (
                <div className="code-box" style={{ margin: 0 }}>
                  <div className="code-tabs">
                    <span style={{ fontSize: "12px", color: "var(--text-2)", padding: "4px 6px" }}>{c.clientSnippets}</span>
                    <button
                      type="button"
                      className="icon-button sm copy-snip"
                      aria-label={c.copySnippet}
                      onClick={() => {
                        const snippet = JSON.stringify({
                          mcpServers: {
                            [selection.row.id]: {
                              url: `${origin}/mcp/${encodeURIComponent(selection.row.id)}`,
                              headers: { Authorization: "Bearer $OPENLYNX_KEY" },
                            },
                          },
                        }, null, 2);
                        navigator.clipboard?.writeText(snippet).then(() => notify(c.snippetCopied)).catch(() => {});
                      }}
                    >
                      <CopyIcon />
                    </button>
                  </div>
                  <pre>{JSON.stringify({
                    mcpServers: {
                      [selection.row.id]: {
                        url: `${origin}/mcp/${encodeURIComponent(selection.row.id)}`,
                        headers: { Authorization: "Bearer $OPENLYNX_KEY" },
                      },
                    },
                  }, null, 2)}</pre>
                </div>
              )}

              <div className="form-actions">
                {kind === "providers" && (
                  <button type="button" className="button primary" onClick={() => open({ mode: "addModels", providerId: selection.row.id })}>
                    <Plus />{c.addModels}
                  </button>
                )}
                <button type="button" className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
                {kind === "keys" && (
                  <button type="button" className="button" onClick={() => open({ mode: "rotate", row: selection.row })}>{c.rotate}</button>
                )}
                <button type="button" className="button danger" onClick={() => open({ mode: "delete", row: selection.row })}>{c.remove}</button>
              </div>
            </>
          )}

          {(selection.mode === "delete" || selection.mode === "rotate") && (
            <>
              <strong className="mono">{selection.row.id}</strong>
              <p style={{ color: "var(--text-2)" }}>{selection.mode === "delete" ? c.deleteNote : c.rotateHint}</p>
              <div className="form-actions">
                <button
                  type="button"
                  className="button danger"
                  disabled={busy}
                  onClick={() => void write(() =>
                    selection.mode === "delete"
                      ? deleteResource(kind, selection.row.id)
                      : saveResource("keys", selection.row.id, { id: selection.row.id, rotate: true }),
                  )}
                >
                  {selection.mode === "delete" ? c.remove : c.rotate}
                </button>
                <button type="button" className="button" disabled={busy} onClick={() => open({ mode: "detail", row: selection.row })}>
                  {c.cancel}
                </button>
              </div>
            </>
          )}

          {error && !formHandlesError && <p role="alert" className="form-error">{error}</p>}
        </Dialog>
      )}
    </section>
  );
}
