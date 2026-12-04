import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Building2, ChevronRight, Copy as CopyIcon, Grid2X2, KeyRound, Plug, Plus, Search } from "lucide-react";
import { NavLink } from "react-router-dom";
import { claimKey, deleteResource, getCatalog, getClaimStatus, listResources, saveResource,
  type IssuedKey, type Resource, type ResourceKind } from "./api";
import type { Copy } from "./copy";
import { Drawer } from "./drawer";
import { QueryError } from "./request-logs";
import { viewResource } from "./resource-fields";
import { ResourceForm } from "./resource-form";

type Selection = { mode: "create" } | { mode: "detail" | "edit" | "delete" | "rotate"; row: Resource };

export function KeySecret({ issued, c, close }: { issued: IssuedKey; c: Copy; close: () => void }) {
  const [message, setMessage] = useState("");
  async function copy() {
    try { await navigator.clipboard.writeText(issued.key); setMessage(c.copied); }
    catch { setMessage(c.manualKey); }
  }
  return <Drawer title={c.saveKey} closeLabel={c.close} onClose={close}><strong>{issued.id}</strong><p>{c.keyOnce}</p>
    <output aria-label={c.clientKey} className="key-secret">{issued.key}</output>
    <div className="form-actions"><button className="button" onClick={() => void copy()}><CopyIcon />{c.copyKey}</button>
      <button className="button primary" onClick={close}>{c.done}</button></div>
    <p role="status">{message}</p></Drawer>;
}

export function Resources({ kind, c, onIssued }: { kind: ResourceKind; c: Copy; onIssued: (key: IssuedKey) => void }) {
  const [search, setSearch] = useState("");
  const [selection, select] = useState<Selection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const client = useQueryClient();
  const list = useQuery({ queryKey: ["console", "list", kind], queryFn: ({ signal }) => listResources(kind, signal) });
  const modelSection = kind === "models" || kind === "providers";
  const catalog = useQuery({ queryKey: ["console", "catalog"], queryFn: ({ signal }) => getCatalog(signal), enabled: modelSection });
  const bootstrap = useQuery({ queryKey: ["console", "bootstrap"], queryFn: ({ signal }) => getClaimStatus(signal), enabled: kind === "keys" });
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
    .filter(({ row, view }) => [row.id, view.title, ...view.columns].some(value => value.toLowerCase().includes(term)));
  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource(kind, row, providers, c);
  const failed = [list, ...(modelSection ? [catalog] : []), ...(kind === "keys" ? [bootstrap] : [])].find(query => query.isError);

  function open(next: Selection | null) {
    setError("");
    select(next);
  }
  async function write(operation: () => Promise<(Resource & { key?: string }) | void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const saved = await operation();
      select(null);
      if (saved?.key) onIssued({ id: saved.id, key: saved.key });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  return <section className="list-page">
    <header className="page-heading resource-heading"><div><h1>{config.title}</h1><p>{config.description}</p></div>
      <button className="button primary" disabled={!list.data || (modelSection && !catalog.data) || busy}
        onClick={() => open({ mode: "create" })}><Plus />{config.add}</button></header>
    {modelSection && <nav className="resource-tabs" aria-label={c.modelViews}>
      <NavLink to="/models" end>{c.models}</NavLink><NavLink to="/models/providers">{c.providers}</NavLink></nav>}
    <div className="toolbar"><label className="list-search"><Search /><input type="search" aria-label={c.searchEntries}
      placeholder={c.searchEntries} value={search} onChange={e => setSearch(e.target.value)} /></label>
      {kind === "keys" && bootstrap.data?.id && <button className="button" disabled={busy}
        onClick={() => void write(claimKey)}><KeyRound />{c.claim}</button>}</div>
    {error && !selection && <p role="alert" className="form-error">{error}</p>}
    {failed?.error ? <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} /> :
      list.isPending || (modelSection && catalog.isPending) ? <p className="loading" role="status">{c.loading}</p> :
      <div className="panel">{entries.length ? <div className="table-scroll"><table>
        <thead><tr>{config.headers.map((header, index) => <th key={header} className={index === 2 ? "optional-col" : undefined}>{header}</th>)}
          <th><span className="visually-hidden">{c.details}</span></th></tr></thead>
        <tbody>{entries.map(({ row, view }) => <tr key={row.id} onClick={() => open({ mode: "detail", row })}>
          <td><button className="target" aria-label={view.title} onClick={e => { e.stopPropagation(); open({ mode: "detail", row }); }}>
            <span className={"plate " + kind}><config.icon /></span><span><strong>{view.title}</strong>{view.subtitle && <small>{view.subtitle}</small>}</span>
          </button></td><td>{view.columns[0]}</td><td className="optional-col">{view.columns[1]}</td><td><ChevronRight /></td></tr>)}</tbody>
      </table></div> : <div className="feedback"><config.icon /><strong>{term ? c.noResults : c.noResources}</strong></div>}</div>}
    {selection && <Drawer title={selection.mode === "delete" ? c.confirmDelete :
      selection.mode === "rotate" ? c.rotateTitle : selection.mode === "create" ? config.add : detail?.title ?? config.title}
      closeLabel={c.close} busy={busy} onClose={() => open(null)}>
      {(selection.mode === "create" || selection.mode === "edit") && <ResourceForm kind={kind} row={row} rows={rows} catalog={providers}
        busy={busy} c={c} cancel={() => open(null)} onSave={body => void write(() => saveResource(kind, row?.id, body))} />}
      {selection.mode === "detail" && detail && <><dl>{detail.details.map(([name, value]) =>
        <div key={name}><dt>{name}</dt><dd>{Array.isArray(value) ?
          <ul className="tool-names">{value.map(tool => <li key={tool}>{tool}</li>)}</ul> : value}</dd></div>)}</dl><div className="form-actions">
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
