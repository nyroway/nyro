import { useState } from "react";
import type { Copy } from "./copy";

export function ProviderKeyForm({ c, busy, onSave, onCancel }: {
  c: Copy;
  busy: boolean;
  onSave: (key: string) => void;
  onCancel?: () => void;
}) {
  const [key, setKey] = useState("");
  return (
    <form autoComplete="off" className={onCancel ? "connect-form" : "inline-key-form"} onSubmit={event => {
      event.preventDefault();
      if (busy || !key.trim()) return;
      onSave(key.trim());
      setKey("");
    }}>
      <fieldset className="resource-fields" disabled={busy}>
        <label>
          {c.upstreamKey}
          <input type="password" required autoComplete="new-password" spellCheck={false} data-initial-focus={onCancel ? "" : undefined}
            value={key} onChange={event => setKey(event.target.value)} />
        </label>
        <div className="key-actions">
          {onCancel && <button type="button" className="button" onClick={onCancel}>{c.cancel}</button>}
          <button type="submit" className="button primary" disabled={!key.trim()}>{c.saveKey}</button>
        </div>
      </fieldset>
    </form>
  );
}
