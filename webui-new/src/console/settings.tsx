import { useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { getSettings, saveSettings } from "./api";
import type { Copy } from "./copy";
import { QueryError } from "./request-logs";

export function Settings({ c }: { c: Copy }) {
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
  </section>;
}
