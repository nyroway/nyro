import { useId, useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import type { Copy } from "./copy";

export function ProviderKeyForm({ c, busy, onSave, onCancel }: {
  c: Copy;
  busy: boolean;
  onSave: (key: string) => void;
  onCancel?: () => void;
}) {
  const [key, setKey] = useState("");
  const [visible, setVisible] = useState(false);
  const inputId = useId();
  return (
    <form autoComplete="off" className={onCancel ? "connect-form" : "inline-key-form"} onSubmit={event => {
      event.preventDefault();
      if (busy || !key.trim()) return;
      onSave(key.trim());
      setKey("");
    }}>
      <fieldset className="resource-fields" disabled={busy}>
        <div className="field-group">
          <label htmlFor={inputId}>{c.upstreamKey}</label>
          <div className="secret-control">
            <input
              id={inputId}
              type={visible ? "text" : "password"}
              required
              autoComplete="new-password"
              spellCheck={false}
              data-initial-focus={onCancel ? "" : undefined}
              value={key}
              onChange={event => setKey(event.target.value)}
            />
            <button
              type="button"
              className="secret-toggle"
              aria-label={visible ? c.hideKey : c.showKey}
              title={visible ? c.hideKey : c.showKey}
              onClick={() => setVisible(v => !v)}
            >
              {visible ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
            </button>
          </div>
        </div>
        <div className="key-actions">
          {onCancel && <button type="button" className="button" onClick={onCancel}>{c.cancel}</button>}
          <button type="submit" className="button primary" disabled={!key.trim()}>{c.saveKey}</button>
        </div>
      </fieldset>
    </form>
  );
}
