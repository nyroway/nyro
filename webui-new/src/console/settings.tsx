import { useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ConsoleApiError, getSettings, savePassword, saveSettings } from "./api";
import type { Copy } from "./copy";
import { QueryError } from "./request-logs";

interface PasswordProps { c: Copy; passwordSet: boolean; onPasswordSaved: () => void }

function PasswordForm({ c, passwordSet, onPasswordSaved }: PasswordProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"passwordMismatch" | "incorrectCurrent" | "passwordTooLong" | "passwordSaveFailed" | null>(null);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const next = String(fields.get("new_password"));
    if (next !== fields.get("confirm_password")) {
      setError("passwordMismatch");
      return;
    }
    if (new TextEncoder().encode(next).byteLength > 1024) {
      setError("passwordTooLong");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await savePassword(next, passwordSet ? String(fields.get("current_password")) : undefined);
      form.reset();
      onPasswordSaved();
    } catch (cause) {
      setError(cause instanceof ConsoleApiError && cause.code === "invalid_current_password" ? "incorrectCurrent" : "passwordSaveFailed");
    } finally {
      setBusy(false);
    }
  }
  return <form className="settings-form password-form" aria-labelledby="password-heading" onSubmit={submit}>
    <h2 id="password-heading">{c.consolePassword}</h2>
    <p className="password-hint">{passwordSet ? c.changePasswordHint : c.setPasswordHint}</p>
    <fieldset className="resource-fields" disabled={busy} onChange={() => setError(null)}>
      {passwordSet && <label>{c.currentPassword}<input name="current_password" type="password" autoComplete="current-password" required
        aria-invalid={error === "incorrectCurrent"} aria-describedby={error === "incorrectCurrent" ? "password-error" : undefined} /></label>}
      <label>{c.newPassword}<input name="new_password" type="password" autoComplete="new-password" required
        aria-invalid={error === "passwordTooLong"} aria-describedby={error === "passwordTooLong" ? "password-error" : undefined} /></label>
      <label>{c.confirmPassword}<input name="confirm_password" type="password" autoComplete="new-password" required
        aria-invalid={error === "passwordMismatch"} aria-describedby={error === "passwordMismatch" ? "password-error" : undefined} /></label>
      {error && <p id="password-error" className="form-error" role="alert">{c[error]}</p>}
      <div className="form-actions"><button type="submit" className="button primary">{passwordSet ? c.changePassword : c.setPassword}</button></div>
    </fieldset>
  </form>;
}

export function Settings({ c, passwordSet, onPasswordSaved }: PasswordProps) {
  const client = useQueryClient();
  const query = useQuery({ queryKey: ["console", "settings"], queryFn: ({ signal }) => getSettings(signal) });
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const days = draft ?? String(query.data?.log_retention_days ?? "");

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setSaved(false);
    setError("");
    try {
      const result = await saveSettings(Number(days));
      client.setQueryData(["console", "settings"], result);
      void client.invalidateQueries({ queryKey: ["console", "activity"] });
      void client.invalidateQueries({ queryKey: ["console", "logs"] });
      setDraft(null);
      setSaved(true);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }
  return <section className="list-page">
    <header className="page-heading"><h1>{c.settings}</h1></header>
    {query.isError ? <QueryError error={query.error} retry={() => void query.refetch()} c={c} /> :
      !query.data ? <p className="loading" role="status">{c.loading}</p> :
      <form className="settings-form" onSubmit={submit}><h2>{c.retentionTitle}</h2>
        <fieldset className="resource-fields" disabled={busy}>
          <div className="retention-row"><div><label htmlFor="retention-days">{c.retentionDays}</label>
            <small id="retention-hint">{c.retentionHint}</small></div>
            <input id="retention-days" type="number" required min={1} max={4294967295} step={1}
              aria-describedby="retention-hint" value={days}
              onChange={e => { setDraft(e.target.value); setSaved(false); setError(""); }} /></div>
          <div className="form-actions"><button className="button primary" type="submit"
            disabled={Number(days) === query.data.log_retention_days}>{c.saveChanges}</button>
            <span role="status">{saved && c.saved}</span></div>
        </fieldset>
        {error && <p role="alert" className="form-error">{error}</p>}
      </form>}
    <PasswordForm c={c} passwordSet={passwordSet} onPasswordSaved={onPasswordSaved} />
  </section>;
}
