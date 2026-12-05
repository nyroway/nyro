import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient, type UseMutationResult } from "@tanstack/react-query";
import { Building2, Check, ChevronRight, Copy as CopyIcon, Grid2X2, KeyRound, Plug, Plus, RefreshCw, Search } from "lucide-react";
import { NavLink } from "react-router-dom";
import { catalogKey, ConsoleApiError, deleteResource, getCatalog, getKeySecret, listResources, saveResource,
  type CatalogProvider, type Resource, type ResourceKind } from "./api";
import type { Copy } from "./copy";
import { Drawer } from "./drawer";
import { QueryError } from "./request-logs";
import { viewResource } from "./resource-fields";
import { ResourceForm } from "./resource-form";

type Selection = { mode: "create" } | { mode: "detail" | "edit" | "delete" | "rotate"; row: Resource }
  | { mode: "copy"; row: Resource; secret: string };

function ModelPreview({ models, c }: { models: string[]; c: Copy }) {
  const shown = models.slice(0, 2);
  const more = models.length - shown.length;
  return <><span className="model-preview">{shown.join(", ") || "—"}</span>
    {more > 0 && <small>{c.moreModels.replace("{n}", String(more))}</small>}</>;
}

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
  const activeCopy = useRef<AbortController | null>(null);
  useEffect(() => () => activeCopy.current?.abort(), []);
  const [copied, setCopied] = useState<string | null>(null);
  useEffect(() => {
    if (copied === null) return;
    const timer = window.setTimeout(() => setCopied(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  const client = useQueryClient();
  const list = useQuery({ queryKey: ["console", "list", kind], queryFn: ({ signal }) => listResources(kind, signal) });
  const modelSection = kind === "models" || kind === "providers";
  const catalog = useQuery({ queryKey: catalogKey, queryFn: ({ signal }) => getCatalog(signal), enabled: modelSection });
  const config = {
    models: { title: c.models, description: c.modelsIntro, add: c.addModel, icon: Grid2X2, headers: [c.publicName, c.source, c.upstreamEndpoint] },
    providers: { title: c.providers, description: c.providersIntro, add: c.addProvider, icon: Building2, headers: [c.provider, c.upstreamKey, c.availableModels] },
    mcps: { title: c.mcpServers, description: c.mcpIntro, add: c.addServer, icon: Plug, headers: [c.server, c.allowedTools, c.upstreamUrl] },
    keys: { title: c.keys, description: c.keysIntro, add: c.addKey, icon: KeyRound, headers: [c.keyId, c.keyAccess, c.clientKey] },
  }[kind];
  const rows = list.data ?? [];
  const providers = catalog.data ?? [];
  const term = search.trim().toLowerCase();
  const entries = rows.map(row => ({ row, view: viewResource(kind, row, providers, c) }))
    .filter(({ row, view }) => !term || [row.id, view.title, ...view.columns].flat().some(value => value.toLowerCase().includes(term)));
  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource(kind, row, providers, c);
  const failed = [list, ...(modelSection ? [catalog] : [])].find(query => query.isError);

  function open(next: Selection | null) {
    activeCopy.current?.abort();
    setError("");
    select(next);
  }
  async function copyKey(row: Resource) {
    activeCopy.current?.abort();
    const request = new AbortController();
    activeCopy.current = request;
    setCopied(null);
    setError("");
    try {
      const manual = await copyClientKey(row.id, request.signal);
      if (request.signal.aborted) return;
      if (manual === undefined) setCopied(row.id);
      else select({ mode: "copy", row, secret: manual });
    } catch (cause) {
      if (!request.signal.aborted) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (activeCopy.current === request) activeCopy.current = null;
    }
  }
  async function write(operation: () => Promise<Resource | void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      setCopied(null);
      select(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  return <section className="list-page">
    <header className="page-heading resource-heading"><div><h1>{config.title}</h1><p>{config.description}</p></div>
      <div className="actions">
        {kind === "providers" && <button className="button" disabled={catalogRefresh.isPending} onClick={() => catalogRefresh.mutate()}>
          <RefreshCw />{catalogRefresh.isPending ? c.refreshingCatalog : c.refreshCatalog}</button>}
        <button className="button primary" disabled={!list.data || (modelSection && !catalog.data) || busy}
          onClick={() => open({ mode: "create" })}><Plus />{config.add}</button></div></header>
    {modelSection && <nav className="resource-tabs" aria-label={c.modelViews}>
      <NavLink to="/models" end>{c.models}</NavLink><NavLink to="/models/providers">{c.providers}</NavLink></nav>}
    <div className="toolbar"><label className="list-search"><Search /><input type="search" aria-label={c.searchEntries}
      placeholder={c.searchEntries} value={search} onChange={e => setSearch(e.target.value)} /></label>
      {kind === "providers" && <span role="status">{catalogRefresh.isSuccess && c.catalogRefreshed}</span>}
      {kind === "providers" && catalogRefresh.isError && <span role="alert" className="form-error">
        {catalogRefresh.error instanceof ConsoleApiError && catalogRefresh.error.code === "catalog_refresh_in_progress"
          ? c.catalogRefreshInProgress : c.catalogRefreshFailed}</span>}</div>
    {error && !selection && <p role="alert" className="form-error">{error}</p>}
    {failed?.error ? <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} /> :
      list.isPending || (modelSection && catalog.isPending) ? <p className="loading" role="status">{c.loading}</p> :
      <div className="panel">{entries.length ? <div className="table-scroll"><table>
        <thead><tr>{config.headers.map((header, index) => <th key={header} className={index === (kind === "keys" ? 1 : 2) ? "optional-col" : undefined}>{header}</th>)}
          <th><span className="visually-hidden">{c.details}</span></th></tr></thead>
        <tbody>{entries.map(({ row, view }) => <tr key={row.id} onClick={() => open({ mode: "detail", row })}>
          <td><button className="target" aria-label={view.title} onClick={e => { e.stopPropagation(); open({ mode: "detail", row }); }}>
            <span className={"plate " + kind}><config.icon /></span><span><strong>{view.title}</strong>{view.subtitle && <small>{view.subtitle}</small>}</span>
          </button></td><td className={kind === "keys" ? "optional-col" : undefined}>{view.columns[0]}</td>
          {kind === "keys" ? <td><div className="client-key-cell"><span aria-label={c.hidden}>••••••••</span><button className="button copy-button" onClick={e => {
            e.stopPropagation(); void copyKey(row);
          }}>{copied === row.id ? <Check /> : <CopyIcon />}<span aria-live="polite">{copied === row.id ? c.copied : c.copyKey}</span></button></div></td> :
            <td className="optional-col">{Array.isArray(view.columns[1])
              ? <ModelPreview models={view.columns[1]} c={c} /> : view.columns[1]}</td>}<td><ChevronRight /></td></tr>)}</tbody>
      </table></div> : <div className="feedback"><config.icon /><strong>{term ? c.noResults : c.noResources}</strong></div>}</div>}
    {selection && <Drawer title={selection.mode === "delete" ? c.confirmDelete :
      selection.mode === "rotate" ? c.rotateTitle : selection.mode === "copy" ? c.copyKey : selection.mode === "create" ? config.add : detail?.title ?? config.title}
      closeLabel={c.close} busy={busy} onClose={() => open(null)}>
      {selection.mode === "copy" && <><strong>{selection.row.id}</strong><p>{c.manualKey}</p>
        <output aria-label={c.clientKey} className="key-secret" tabIndex={0}>{selection.secret}</output>
        <button className="button" onClick={() => open(null)}>{c.done}</button></>}
      {(selection.mode === "create" || selection.mode === "edit") && <ResourceForm kind={kind} row={row} rows={rows} catalog={providers}
        busy={busy} c={c} cancel={() => open(null)} onSave={body => void write(() => saveResource(kind, row?.id, body))} />}
      {selection.mode === "detail" && detail && <><dl>{detail.details.map(([name, value]) =>
        <div key={name}><dt>{name}</dt><dd>{Array.isArray(value) ?
          <ul className={kind === "providers" ? "model-names" : "tool-names"} aria-label={name} tabIndex={kind === "providers" ? 0 : undefined}>
            {value.map(item => <li key={item}>{item}</li>)}</ul> : value}</dd></div>)}</dl><div className="form-actions">
        <button className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
        {kind === "keys" && <button className="button" onClick={() => open({ mode: "rotate", row: selection.row })}>{c.rotate}</button>}
        <button className="button danger" onClick={() => open({ mode: "delete", row: selection.row })}>{c.remove}</button></div></>}
      {(selection.mode === "delete" || selection.mode === "rotate") && <><strong>{selection.row.id}</strong>
        <p>{selection.mode === "delete" ? c.deleteNote : c.rotateHint}</p><div className="form-actions">
          <button className="button danger" disabled={busy} onClick={() => void write(() => selection.mode === "delete" ?
            deleteResource(kind, selection.row.id) : saveResource("keys", selection.row.id, { id: selection.row.id, rotate: true }))}>
            {selection.mode === "delete" ? c.remove : c.rotate}</button>
          <button className="button" disabled={busy} onClick={() => open({ mode: "detail", row: selection.row })}>{c.cancel}</button></div></>}
      {error && <p role="alert" className="form-error">{error}</p>}
    </Drawer>}
  </section>;
}
