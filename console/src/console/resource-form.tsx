import { useState, type FormEvent } from "react";
import { Plus, X } from "lucide-react";
import type { CatalogProvider, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { modelName } from "./resource-fields";

function sameOrigin(saved: string | null | undefined, next: string) {
  if (!saved) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

function detectProtocol(raw: string): string | null {
  let url: URL;
  try { url = new URL(raw); } catch { return null; }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;
  const path = url.pathname;
  if (path.endsWith("/messages")) return "Anthropic Messages";
  if (path.endsWith("/responses")) return "OpenAI Responses";
  if (path.endsWith("/embeddings")) return "OpenAI Embeddings";
  if (/\/models\/[^/]+:generateContent$/.test(path)) return "Gemini generateContent";
  if (path.endsWith("/chat/completions")) return "OpenAI Chat Completions";
  return null;
}

export function ResourceForm({
  kind,
  row,
  rows,
  catalog,
  busy,
  c,
  onSave,
  cancel,
}: {
  kind: ResourceKind;
  row?: Resource;
  rows: Resource[];
  catalog: CatalogProvider[];
  busy: boolean;
  c: Copy;
  onSave: (body: object) => void;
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

  const namespace = modelName(id.trim()).provider;
  const createCustom = kind === "models" && !row;
  const custom = createCustom || (kind === "models" && namespace === "openlynx");
  const savedQuery = row?.has_url_query && row.api_base === base.trim();
  const provider = !custom && catalog.find(p => p.id === namespace);
  const keepCredential = row?.has_api_key && (kind === "providers" ? row.id === id
    : kind === "mcps" ? sameOrigin(row.url, url) : sameOrigin(row.api_base, base));
  const clearToken = Boolean(keepCredential && removeToken);
  const detected = custom ? detectProtocol(base.trim()) : null;

  function submit(event: FormEvent) {
    event.preventDefault();
    const body: Record<string, unknown> = { id: kind === "keys" ? id : id.trim() };
    if (custom) {
      if (createCustom) body.id = "openlynx/" + id.trim();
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

  return (
    <form onSubmit={submit} autoComplete="off" className={createCustom ? "custom-model-form" : undefined}>
      <fieldset className="resource-fields" disabled={busy}>
        {kind === "providers" ? (
          <label>
            {c.provider}
            <select value={id} required onChange={e => {
              setSecret("");
              setId(e.target.value);
            }}>
              {available.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
            </select>
          </label>
        ) : (
          <div>
            <label>
              {createCustom ? c.clientModelName : kind === "models" ? c.configId : kind === "mcps" ? c.serverId : c.keyId}
              <input
                value={id}
                onChange={e => setId(e.target.value)}
                required
                list={kind === "models" && provider ? "model-suggestions" : undefined}
                spellCheck={false}
                aria-describedby={kind === "models" ? "config-hint" : undefined}
              />
            </label>
            {kind === "models" && <small id="config-hint">{createCustom ? c.clientModelHint : c.configHint}</small>}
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
                placeholder={createCustom ? "https://api.example.com/v1/messages" : undefined}
              />
            </label>
            {detected ? (
              <span className="detect-pill" id="endpoint-hint"><i />{c.detectedProtocol}: <strong>{detected}</strong></span>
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

        {!createCustom && (
          <div className="form-actions">
            <button className="button primary" type="submit">{c.save}</button>
            <button className="button" type="button" onClick={cancel}>{c.cancel}</button>
          </div>
        )}
      </fieldset>
      {createCustom && (
        <footer className="modal-footer">
          <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
          <button type="submit" className="button primary" disabled={busy || !id.trim() || !base.trim() || !secret.trim()}>{c.addEndpoint}</button>
        </footer>
      )}
    </form>
  );
}
