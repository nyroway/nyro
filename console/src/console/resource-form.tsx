import { useId, useState, type FormEvent } from "react";
import { Eye, EyeOff, Plus, X } from "lucide-react";
import type { ApiId, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { EndpointField } from "./endpoint-field";
import {
  authenticationHeader,
  detectProtocol,
  isValidHeaderName,
  protocolById,
  resolveEndpointUrl,
  splitSavedEndpoint,
} from "./provider-endpoints";
import { modelName, type ProviderOption } from "./resource-fields";

function sameOrigin(saved: string | null | undefined, next: string | undefined) {
  if (!saved || !next) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

function generateCustomProviderId(existing: ProviderOption[]) {
  const used = new Set(existing.map(p => p.id));
  for (let attempt = 0; attempt < 16; attempt++) {
    const bytes = new Uint8Array(4);
    if (typeof crypto !== "undefined" && crypto.getRandomValues) {
      crypto.getRandomValues(bytes);
    } else {
      for (let i = 0; i < 4; i++) bytes[i] = Math.floor(Math.random() * 256);
    }
    const hex = Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
    const candidate = `openlynx-${hex}`;
    if (!used.has(candidate)) return candidate;
  }
  return `openlynx-${Date.now().toString(16).slice(-8)}`;
}

export function ResourceForm({
  kind,
  row,
  providers,
  busy,
  error,
  c,
  onSave,
  onNamePreview,
  cancel,
}: {
  kind: ResourceKind;
  row?: Resource;
  providers: ProviderOption[];
  busy: boolean;
  error?: string;
  c: Copy;
  onSave: (body: object) => void;
  onNamePreview?: (name: string) => void;
  cancel: () => void;
}) {
  const initialEndpoint = row?.api_base ? splitSavedEndpoint(row.api_base) : { baseUrl: "", api: "chat-completions" as ApiId };
  const [generatedId] = useState(() => row?.id ?? generateCustomProviderId(providers));
  const [id, setId] = useState(row?.id ?? "");
  const [name, setName] = useState(row?.name?.trim() ?? "");
  const [alias, setAlias] = useState(row ? (row.alias ?? modelName(row.id).name) : "");
  const [upstreamModel, setUpstreamModel] = useState("");
  const [base, setBase] = useState(initialEndpoint.baseUrl);
  const [api, setApi] = useState<ApiId>(initialEndpoint.api);
  const [secret, setSecret] = useState("");
  const [secretVisible, setSecretVisible] = useState(false);
  const [url, setUrl] = useState(row?.url ?? "");
  const [tools, setTools] = useState(row?.allowed_tools ?? [""]);
  const [removeToken, setRemoveToken] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);
  const [authMode, setAuthMode] = useState<string>(row?.auth?.type === "header"
    ? (row.auth.name.toLowerCase() === "x-api-key" ? "api-key" : "header") : row?.auth?.type ?? "default");
  const [headerName, setHeaderName] = useState(row?.auth?.type === "header" ? row.auth.name : "");

  const keyInputId = useId();
  const createModel = kind === "models" && !row;
  const customProvider = kind === "providers" && (!row || Boolean(row.api_base));
  const effectiveId = customProvider ? (row?.id ?? generatedId) : id;
  const namespace = modelName(effectiveId.trim()).provider;
  const hasEndpoint = customProvider || createModel || (kind === "models" && namespace === "openlynx");
  const effectiveUpstreamName = createModel
    ? (upstreamModel.trim() || id.trim())
    : modelName(id.trim()).name;
  const resolvedEndpoint = hasEndpoint
    ? resolveEndpointUrl(base, api, customProvider ? undefined : effectiveUpstreamName)
    : undefined;
  const savedQuery = Boolean(row?.has_url_query && resolvedEndpoint && row.api_base === resolvedEndpoint);
  const provider = !hasEndpoint && providers.find(p => p.id === namespace)?.catalog;
  const keepCredential = row?.has_api_key && (kind === "providers"
    ? row.id === effectiveId && (!customProvider || sameOrigin(row.api_base, resolvedEndpoint))
    : kind === "mcps" ? sameOrigin(row.url, url) : sameOrigin(row.api_base, resolvedEndpoint));
  const clearToken = Boolean(keepCredential && removeToken);
  const detected = resolvedEndpoint ? protocolById(api) : undefined;
  const headerPreview = customProvider && authenticationHeader(authMode, headerName, detected?.header);
  const headerInvalid = customProvider && authMode === "header" && headerName.trim().length > 0 && !isValidHeaderName(headerName);
  const modalForm = createModel || customProvider;

  function handleBaseChange(next: string) {
    const pasted = detectProtocol(next);
    if (pasted) setApi(pasted.id);
    if (customProvider && row && !sameOrigin(row.api_base, resolveEndpointUrl(next, pasted?.id ?? api))) {
      setSecret("");
    }
    setBase(next);
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const trimmedKey = secret.trim();
    const body: Record<string, unknown> = { id: kind === "keys" ? effectiveId : effectiveId.trim() };
    if (hasEndpoint && resolvedEndpoint) {
      if (createModel) {
        const clientName = id.trim();
        const upstream = upstreamModel.trim();
        body.id = "openlynx/" + (upstream || clientName);
        if (upstream && upstream !== clientName) {
          body.alias = clientName;
        }
      }
      body.api_base = resolvedEndpoint;
      if (savedQuery && keepQuery) body.has_url_query = true;
    } else if (kind === "models" && row?.has_api_key) {
      // A model renamed into a provider namespace inherits its credential.
      body.api_key = null;
    }
    if (kind === "models" && row) {
      const upstreamName = modelName(id.trim()).name;
      const trimmedAlias = alias.trim();
      if (trimmedAlias && trimmedAlias !== upstreamName) {
        body.alias = trimmedAlias;
      }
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
    if (kind === "mcps" && (clearToken || (row?.has_api_key && !keepCredential && !trimmedKey))) body.api_key = null;
    else if ((kind === "providers" || kind === "mcps" || hasEndpoint) && trimmedKey) body.api_key = trimmedKey;
    onSave(body);
  }

  return (
    <form onSubmit={submit} autoComplete="off" className={customProvider ? "custom-provider-form" : createModel ? "custom-model-form" : undefined}>
      <fieldset className="resource-fields" disabled={busy}>
        {customProvider ? (
          <label>
            {c.providerName}
            <input
              value={name}
              required
              data-initial-focus=""
              placeholder="SiliconFlow"
              onChange={e => {
                setName(e.target.value);
                onNamePreview?.(e.target.value);
              }}
            />
          </label>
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
        ) : createModel ? (
          <>
            <div>
              <label>
                {c.clientModelName}
                <input
                  value={id}
                  onChange={e => setId(e.target.value)}
                  required
                  spellCheck={false}
                  aria-describedby="config-hint"
                />
              </label>
              <small id="config-hint">{c.clientModelHint}</small>
            </div>
            <div>
              <label>
                {c.upstreamModel}
                <input
                  value={upstreamModel}
                  onChange={e => setUpstreamModel(e.target.value)}
                  placeholder={id.trim() || c.optional}
                  spellCheck={false}
                  aria-describedby="upstream-model-hint"
                />
              </label>
              <small id="upstream-model-hint">{c.optionalUpstreamIdHint}</small>
            </div>
          </>
        ) : (
          <>
            {kind === "models" && (
              <label>
                {c.publicName}
                <input
                  value={alias}
                  onChange={e => setAlias(e.target.value)}
                  required
                  spellCheck={false}
                />
              </label>
            )}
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
                    <option key={model.id} value={provider.id + "/" + model.id} />
                  ))}
                </datalist>
              )}
            </div>
          </>
        )}

        {hasEndpoint && (
          <EndpointField
            c={c}
            value={base}
            api={api}
            onApiChange={setApi}
            resolvedEndpoint={resolvedEndpoint}
            keptQuery={savedQuery && keepQuery}
            onChange={handleBaseChange}
          />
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
              {tools.map((toolName, i) => (
                <div className="tool-entry" key={i}>
                  <textarea
                    required
                    rows={1}
                    value={toolName}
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
          <div className="field-group">
            <label htmlFor={keyInputId}>{kind === "mcps" ? c.token : c.upstreamKey}</label>
            <div className="secret-control">
              <input
                id={keyInputId}
                type={secretVisible ? "text" : "password"}
                autoComplete="new-password"
                required={kind !== "mcps" && !keepCredential}
                disabled={clearToken}
                aria-describedby={row?.has_api_key || kind === "mcps" ? "key-hint" : undefined}
                value={secret}
                onChange={e => setSecret(e.target.value)}
              />
              <button
                type="button"
                className="secret-toggle"
                aria-label={secretVisible ? c.hideKey : c.showKey}
                title={secretVisible ? c.hideKey : c.showKey}
                onClick={() => setSecretVisible(v => !v)}
              >
                {secretVisible ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
              </button>
            </div>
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
          <details className="provider-auth" open={Boolean(row?.auth)}>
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
              <div>
                <label>
                  {c.headerName}
                  <input
                    required
                    spellCheck={false}
                    autoCapitalize="none"
                    placeholder="X-Upstream-Key"
                    aria-invalid={headerInvalid || undefined}
                    value={headerName}
                    onChange={e => setHeaderName(e.target.value)}
                  />
                </label>
                {headerInvalid && <small className="field-error">{c.invalidHeaderName}</small>}
              </div>
            )}
          </details>
        )}

        {kind === "mcps" && keepCredential && (
          <label className="checkbox">
            <input type="checkbox" checked={removeToken} onChange={e => setRemoveToken(e.target.checked)} />
            {c.removeToken}
          </label>
        )}

        {!modalForm && error && <p role="alert" className="form-error">{error}</p>}

        {!modalForm && (
          <div className="form-actions">
            <button
              className="button primary"
              type="submit"
              disabled={(hasEndpoint && !resolvedEndpoint) || (kind === "models" && !alias.trim())}
            >
              {c.save}
            </button>
            <button className="button" type="button" onClick={cancel}>{c.cancel}</button>
          </div>
        )}
      </fieldset>
      {modalForm && (
        <>
          {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
          <footer className="modal-footer">
            <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
            <button type="submit" className="button primary"
              disabled={busy
                || (customProvider ? !name.trim() : !id.trim())
                || !resolvedEndpoint
                || (!keepCredential && !secret.trim())
                || (authMode === "header" && (!headerName.trim() || headerInvalid))}>
              {customProvider ? (row ? c.save : c.addProvider) : c.addEndpoint}
            </button>
          </footer>
        </>
      )}
    </form>
  );
}
