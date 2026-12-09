import { useState, type FormEvent } from "react";
import { Plus, X } from "lucide-react";
import type { Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { EndpointField } from "./endpoint-field";
import { authenticationHeader, detectProtocol, geminiModelPlaceholder } from "./provider-endpoints";
import { modelName, type ProviderOption } from "./resource-fields";

function sameOrigin(saved: string | null | undefined, next: string) {
  if (!saved) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

export function ResourceForm({
  kind,
  row,
  providers,
  busy,
  c,
  onSave,
  cancel,
}: {
  kind: ResourceKind;
  row?: Resource;
  providers: ProviderOption[];
  busy: boolean;
  c: Copy;
  onSave: (body: object) => void;
  cancel: () => void;
}) {
  const [id, setId] = useState(row?.id ?? "");
  const [name, setName] = useState(row?.name?.trim() ?? "");
  const [base, setBase] = useState(row?.api_base ?? "");
  const [secret, setSecret] = useState("");
  const [url, setUrl] = useState(row?.url ?? "");
  const [tools, setTools] = useState(row?.allowed_tools ?? [""]);
  const [removeToken, setRemoveToken] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);
  const [authMode, setAuthMode] = useState<string>(row?.auth?.type === "header"
    ? (row.auth.name.toLowerCase() === "x-api-key" ? "api-key" : "header") : row?.auth?.type ?? "default");
  const [headerName, setHeaderName] = useState(row?.auth?.type === "header" ? row.auth.name : "");

  const namespace = modelName(id.trim()).provider;
  const createModel = kind === "models" && !row;
  const customProvider = kind === "providers" && (!row || Boolean(row.api_base));
  const hasEndpoint = customProvider || createModel || (kind === "models" && namespace === "openlynx");
  const unavailableId = customProvider && (id === "openlynx" || (row?.id !== id && providers.some(p => p.id === id)));
  const savedQuery = row?.has_url_query && row.api_base === base.trim();
  const provider = !hasEndpoint && providers.find(p => p.id === namespace)?.catalog;
  const keepCredential = row?.has_api_key && (kind === "providers" ? row.id === id && (!customProvider || sameOrigin(row.api_base, base))
    : kind === "mcps" ? sameOrigin(row.url, url) : sameOrigin(row.api_base, base));
  const clearToken = Boolean(keepCredential && removeToken);
  const detected = hasEndpoint && (customProvider || !geminiModelPlaceholder(base.trim())) ? detectProtocol(base.trim()) : undefined;
  const headerPreview = customProvider && authenticationHeader(authMode, headerName, detected?.header);
  const modalForm = createModel || customProvider;

  function submit(event: FormEvent) {
    event.preventDefault();
    const body: Record<string, unknown> = { id: kind === "keys" ? id : id.trim() };
    if (hasEndpoint) {
      if (createModel) body.id = "openlynx/" + id.trim();
      body.api_base = base.trim();
      if (savedQuery && keepQuery) body.has_url_query = true;
    } else if (kind === "models" && row?.has_api_key) {
      // A model renamed into a provider namespace inherits its credential.
      body.api_key = null;
    }
    if (customProvider) {
      if (name.trim()) body.name = name.trim();
      if (authMode === "bearer") body.auth = { type: "bearer" };
      else if (authMode === "api-key") body.auth = { type: "header", name: "x-api-key" };
      else if (authMode === "header") body.auth = { type: "header", name: headerName.trim() };
      else if (row?.auth) body.auth = null;
    }
    if (kind === "mcps") {
      body.url = url.trim();
      body.allowed_tools = tools;
    }
    if (kind === "mcps" && (clearToken || (row?.has_api_key && !keepCredential && !secret))) body.api_key = null;
    else if ((kind === "providers" || kind === "mcps" || hasEndpoint) && secret) body.api_key = secret;
    onSave(body);
  }

  return (
    <form onSubmit={submit} autoComplete="off" className={customProvider ? "custom-provider-form" : createModel ? "custom-model-form" : undefined}>
      <fieldset className="resource-fields" disabled={busy}>
        {customProvider ? (
          <div className="provider-identity">
            <label>
              {c.providerId}
              <input value={id} required data-initial-focus="" spellCheck={false} autoCapitalize="none"
                pattern={"[a-z0-9][a-z0-9._\\-]*"} maxLength={2048} placeholder="my-provider"
                aria-describedby="provider-id-hint" aria-invalid={unavailableId || undefined}
                onChange={e => { setId(e.target.value); if (row) setSecret(""); }} />
            </label>
            <label>
              {c.displayName}
              <input value={name} placeholder={c.optional} onChange={e => setName(e.target.value)} />
            </label>
            <small id="provider-id-hint" className={unavailableId ? "field-error" : undefined}>
              {unavailableId ? c.providerIdUnavailable : c.providerIdHint}
            </small>
          </div>
        ) : kind === "providers" ? (
          <label>
            {c.provider}
            <select value={id} required onChange={e => {
              setSecret("");
              setId(e.target.value);
            }}>
              {providers.filter(p => p.id === row?.id || !p.credential).map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
        ) : (
          <div>
            <label>
              {createModel ? c.clientModelName : kind === "models" ? c.configId : kind === "mcps" ? c.serverId : c.keyId}
              <input
                value={id}
                onChange={e => setId(e.target.value)}
                required
                list={kind === "models" && provider ? "model-suggestions" : undefined}
                spellCheck={false}
                aria-describedby={kind === "models" ? "config-hint" : undefined}
              />
            </label>
            {kind === "models" && <small id="config-hint">{createModel ? c.clientModelHint : c.configHint}</small>}
            {kind === "models" && provider && (
              <datalist id="model-suggestions">
                {provider.models.map(model => (
                  <option key={model} value={provider.id + "/" + model} />
                ))}
              </datalist>
            )}
          </div>
        )}

        {hasEndpoint && (
          <EndpointField c={c} value={base} protocol={detected?.name} singleModel={!customProvider} keptQuery={savedQuery && keepQuery}
            onChange={value => {
              if (customProvider && row && !sameOrigin(base, value)) setSecret("");
              setBase(value);
            }} />
        )}

        {hasEndpoint && savedQuery && (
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

        {(kind === "providers" || kind === "mcps" || hasEndpoint) && (
          <div>
            <label>
              {kind === "mcps" ? c.token : c.upstreamKey}
              <input
                type="password"
                autoComplete="new-password"
                required={kind !== "mcps" && !keepCredential}
                disabled={clearToken}
                aria-describedby={row?.has_api_key || kind === "mcps" ? "key-hint" : undefined}
                value={secret}
                onChange={e => setSecret(e.target.value)}
              />
            </label>
            {keepCredential ? (
              <small id="key-hint">{c.keepKey}</small>
            ) : row?.has_api_key ? (
              <small id="key-hint">{kind === "mcps" ? c.newDestinationToken : c.newDestinationKey}</small>
            ) : kind === "mcps" ? (
              <small id="key-hint">{c.optionalToken}</small>
            ) : null}
            {headerPreview && <output aria-label={c.authHeader} className="endpoint-preview">{headerPreview}</output>}
          </div>
        )}

        {customProvider && (
          <details className="provider-auth">
            <summary>{c.advancedOptions}</summary>
            <label>
              {c.authentication}
              <select value={authMode} onChange={e => setAuthMode(e.target.value)}>
                <option value="default">{c.protocolDefault}</option>
                <option value="bearer">{c.bearer}</option>
                <option value="api-key">{c.apiKeyHeader}</option>
                <option value="header">{c.customHeader}</option>
              </select>
            </label>
            {authMode === "header" && (
              <label>
                {c.headerName}
                <input required spellCheck={false} autoCapitalize="none" placeholder="X-Upstream-Key"
                  value={headerName} onChange={e => setHeaderName(e.target.value)} />
              </label>
            )}
          </details>
        )}

        {kind === "mcps" && keepCredential && (
          <label className="checkbox">
            <input type="checkbox" checked={removeToken} onChange={e => setRemoveToken(e.target.checked)} />
            {c.removeToken}
          </label>
        )}

        {!modalForm && (
          <div className="form-actions">
            <button className="button primary" type="submit" disabled={hasEndpoint && !detected}>{c.save}</button>
            <button className="button" type="button" onClick={cancel}>{c.cancel}</button>
          </div>
        )}
      </fieldset>
      {modalForm && (
        <footer className="modal-footer">
          <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
          <button type="submit" className="button primary"
            disabled={busy || unavailableId || !id.trim() || !detected
              || (!keepCredential && !secret.trim()) || (authMode === "header" && !headerName.trim())}>
            {customProvider ? (row ? c.save : c.addProvider) : c.addEndpoint}
          </button>
        </footer>
      )}
    </form>
  );
}
