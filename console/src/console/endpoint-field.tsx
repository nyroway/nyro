import { useId } from "react";
import type { ApiId } from "./api";
import type { Copy } from "./copy";
import { maskedEndpoint, protocols } from "./provider-endpoints";

export function EndpointField({
  value,
  onChange,
  api,
  onApiChange,
  resolvedEndpoint,
  c,
  keptQuery = false,
}: {
  value: string;
  onChange: (value: string) => void;
  api: ApiId;
  onApiChange: (api: ApiId) => void;
  resolvedEndpoint?: string;
  c: Copy;
  keptQuery?: boolean;
}) {
  const inputId = useId();
  const apiId = useId();
  const raw = value.trim();

  return (
    <div className="endpoint-stack">
      <div className="endpoint-row-fields">
        <div className="field-group">
          <label htmlFor={inputId}>{c.baseUrl}</label>
          <input
            id={inputId}
            type="text"
            inputMode="url"
            required
            value={value}
            spellCheck={false}
            placeholder="https://api.example.com/v1"
            aria-describedby={inputId + "-hint"}
            onChange={event => onChange(event.target.value)}
          />
        </div>
        <div className="field-group">
          <label htmlFor={apiId}>{c.apiProtocol}</label>
          <select id={apiId} value={api} onChange={event => onApiChange(event.target.value as ApiId)}>
            {protocols.map(p => (
              <option key={p.id} value={p.id}>{p.name}</option>
            ))}
          </select>
        </div>
      </div>
      {resolvedEndpoint ? (
        <output aria-label={c.effectiveEndpoint} className="endpoint-preview" id={inputId + "-hint"}>
          {maskedEndpoint(resolvedEndpoint, keptQuery)}
        </output>
      ) : (
        <small id={inputId + "-hint"} className={raw ? "field-error" : undefined}>
          {c.baseUrlHint}
        </small>
      )}
    </div>
  );
}
