import { useState, type FormEvent } from "react";
import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { modelName } from "./resource-fields";

export function ResourceForm({ kind, row, rows, catalog, busy, c, onSave, cancel }: {
  kind: ResourceKind; row?: Resource; rows: Resource[]; catalog: CatalogProvider[]; busy: boolean; c: Copy;
  onSave: (body: object) => void; cancel: () => void;
}) {
  const available = catalog.filter(p => p.id === row?.id || !rows.some(r => r.id === p.id));
  const [id, setId] = useState(row?.id ?? (kind === "providers" ? available[0]?.id ?? "" : ""));
  const [base, setBase] = useState(row?.api_base ?? "");
  const [secret, setSecret] = useState("");
  const [keepQuery, setKeepQuery] = useState(true);
  const namespace = modelName(id.trim()).provider;
  const custom = kind === "models" && namespace === "openlynx";
  const savedQuery = row?.has_url_query && row.api_base === base.trim();
  const provider = catalog.find(p => p.id === namespace);

  function submit(event: FormEvent) {
    event.preventDefault();
    const body: Record<string, unknown> = { id: id.trim() };
    if (custom) {
      body.api_base = base.trim();
      if (savedQuery && keepQuery) body.has_url_query = true;
    } else if (kind === "models" && row?.has_api_key) {
      // A model renamed into a provider namespace inherits its credential.
      body.api_key = null;
    }
    if ((kind === "providers" || custom) && secret) body.api_key = secret;
    onSave(body);
  }

  if (kind === "providers" && !available.length) return <p>{c.noProviders}</p>;
  return <form onSubmit={submit} autoComplete="off">
    <fieldset className="resource-fields" disabled={busy}>
      {kind === "providers" ? <label>{c.provider}
        <select value={id} onChange={e => setId(e.target.value)} required>
          {available.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select></label> : <div><label>{kind === "models" ? c.configId : c.keyId}
        <input value={id} onChange={e => setId(e.target.value)} required list={provider ? "model-suggestions" : undefined}
          spellCheck={false} aria-describedby={kind === "models" ? "config-hint" : undefined} /></label>
        {kind === "models" && <small id="config-hint">{c.configHint}</small>}
        {kind === "models" && provider && <datalist id="model-suggestions">{provider.models.map(model =>
          <option key={model} value={provider.id + "/" + model} />)}</datalist>}</div>}
      {custom && <div><label>{c.upstreamEndpoint}<input type="url" required value={base} spellCheck={false}
        onChange={e => setBase(e.target.value)} aria-describedby="endpoint-hint" /></label><small id="endpoint-hint">{c.endpointHint}</small></div>}
      {custom && savedQuery && <div><label className="checkbox"><input type="checkbox" checked={keepQuery}
        onChange={e => setKeepQuery(e.target.checked)} />{c.querySaved}</label><small>{c.queryHint}</small></div>}
      {(kind === "providers" || custom) && <div><label>{c.upstreamKey}
        <input type="password" autoComplete="new-password" required={!row?.has_api_key} value={secret}
          onChange={e => setSecret(e.target.value)} /></label>{row?.has_api_key && <small>{c.keepKey}</small>}</div>}
      <div className="form-actions"><button className="button primary" type="submit">{c.save}</button>
        <button className="button" type="button" onClick={cancel}>{c.cancel}</button></div>
    </fieldset>
  </form>;
}
