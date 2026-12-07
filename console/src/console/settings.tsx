import { useRef, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { clearPassword, ConsoleApiError, getSettings, savePassword, saveSettings } from "./api";
import { OpenLynxMark } from "./brand-logo";
import type { Copy } from "./copy";
import { QueryError } from "./request-logs";
import type { ThemeMode } from "./theme";
import { useToast } from "./toast-context";

interface PasswordProps {
  c: Copy;
  passwordSet: boolean;
  onPasswordChanged: (passwordSet: boolean) => void;
}

function PasswordForm({ c, passwordSet, onPasswordChanged }: PasswordProps) {
  const notify = useToast();
  const currentInput = useRef<HTMLInputElement>(null);
  const [removing, setRemoving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"passwordMismatch" | "incorrectCurrent" | "passwordTooLong" | "passwordUpdateFailed" | null>(null);

  function toggleRemoval() {
    currentInput.current?.form?.reset();
    currentInput.current?.focus();
    setError(null);
    setRemoving(value => !value);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const current = String(fields.get("current_password") ?? "");
    setBusy(true);
    setError(null);
    try {
      if (removing) {
        await clearPassword(current);
        notify(c.passwordRemoved);
      } else {
        const next = String(fields.get("new_password"));
        if (next !== fields.get("confirm_password")) {
          setError("passwordMismatch");
          return;
        }
        if (new TextEncoder().encode(next).byteLength > 1024) {
          setError("passwordTooLong");
          return;
        }
        await savePassword(next, passwordSet ? current : undefined);
      }
      form.reset();
      onPasswordChanged(!removing);
    } catch (cause) {
      setError(cause instanceof ConsoleApiError && cause.code === "invalid_current_password" ? "incorrectCurrent" : "passwordUpdateFailed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="settings-section">
      <div>
        <h2 id="password-heading">{c.consolePassword}</h2>
        <p id="password-hint" className="settings-desc">{removing ? c.removePasswordHint : passwordSet ? c.changePasswordHint : c.setPasswordHint}</p>
      </div>
      <form className="settings-body" aria-labelledby="password-heading" aria-describedby="password-hint" onSubmit={submit}>
        <fieldset className="resource-fields" disabled={busy} onChange={() => setError(null)}>
          {passwordSet && (
            <label>
              {c.currentPassword}
              <input
                ref={currentInput}
                name="current_password"
                type="password"
                autoComplete="current-password"
                required
                aria-invalid={error === "incorrectCurrent"}
                aria-describedby={error === "incorrectCurrent" ? "password-error" : undefined}
              />
            </label>
          )}
          {!removing && (
            <>
              <label>
                {c.newPassword}
                <input
                  name="new_password"
                  type="password"
                  autoComplete="new-password"
                  required
                  aria-invalid={error === "passwordTooLong"}
                  aria-describedby={error === "passwordTooLong" ? "password-error" : undefined}
                />
              </label>
              <label>
                {c.confirmPassword}
                <input
                  name="confirm_password"
                  type="password"
                  autoComplete="new-password"
                  required
                  aria-invalid={error === "passwordMismatch"}
                  aria-describedby={error === "passwordMismatch" ? "password-error" : undefined}
                />
              </label>
            </>
          )}
          {error && <p id="password-error" className="form-error" role="alert">{c[error]}</p>}
          <div className="form-actions">
            <button type="submit" className={removing ? "button danger" : "button primary"}>
              {removing ? c.removePassword : passwordSet ? c.changePassword : c.setPassword}
            </button>
            {passwordSet && (
              <button type="button" className={removing ? "button" : "button danger"} onClick={toggleRemoval}>
                {removing ? c.cancel : c.removePassword}
              </button>
            )}
          </div>
        </fieldset>
      </form>
    </section>
  );
}

export function Settings({
  c,
  passwordSet,
  onPasswordChanged,
  themeMode,
  setThemeMode,
}: PasswordProps & {
  themeMode: ThemeMode;
  setThemeMode: (mode: ThemeMode) => void;
}) {
  const client = useQueryClient();
  const notify = useToast();
  const query = useQuery({ queryKey: ["console", "settings"], queryFn: ({ signal }) => getSettings(signal) });
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const days = draft ?? String(query.data?.log_retention_days ?? "");
  const numericDays = Math.min(90, Math.max(1, Number(days) || 1));
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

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
      notify(c.saved);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.settings}</h1>
          <p>{c.settingsSummary}</p>
        </div>
      </header>

      <div className="settings-stack">
        <section className="settings-section">
          <div>
            <h2>{c.retentionTitle}</h2>
            <p className="settings-desc">{c.retentionHint}</p>
          </div>
          {query.isError ? (
            <QueryError error={query.error} retry={() => void query.refetch()} c={c} />
          ) : !query.data ? (
            <p className="loading" role="status">{c.loading}</p>
          ) : (
            <form className="settings-body" onSubmit={submit}>
              <fieldset className="resource-fields" disabled={busy}>
                <div className="retention-row">
                  <label htmlFor="retention-days">{c.retentionDays}</label>
                  <div className="retention-inputs">
                    <input
                      type="range"
                      min={1}
                      max={90}
                      value={numericDays}
                      aria-hidden="true"
                      tabIndex={-1}
                      onChange={e => { setDraft(e.target.value); setSaved(false); setError(""); }}
                    />
                    <input
                      id="retention-days"
                      type="number"
                      required
                      min={1}
                      max={4294967295}
                      step={1}
                      aria-describedby="retention-hint"
                      value={days}
                      onChange={e => { setDraft(e.target.value); setSaved(false); setError(""); }}
                    />
                  </div>
                  <small id="retention-hint">{c.retentionHint}</small>
                </div>
                <div className="form-actions">
                  <button className="button primary" type="submit" disabled={Number(days) === query.data.log_retention_days}>
                    {c.saveChanges}
                  </button>
                  <span role="status" className="toolbar-status">{saved && c.saved}</span>
                </div>
              </fieldset>
              {error && <p role="alert" className="form-error">{error}</p>}
            </form>
          )}
        </section>

        <PasswordForm c={c} passwordSet={passwordSet} onPasswordChanged={onPasswordChanged} />

        <section className="settings-section">
          <div>
            <h2>{c.appearance}</h2>
            <p className="settings-desc">{c.appearanceHint}</p>
          </div>
          <div className="settings-body">
            <div className="theme-grid" role="group" aria-label={c.appearance}>
              {([
                ["dark", c.themeDark],
                ["light", c.themeLight],
                ["system", c.themeSystem],
              ] as const).map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  className="theme-opt"
                  aria-pressed={themeMode === mode}
                  onClick={() => setThemeMode(mode)}
                >
                  <div className={"theme-pv " + mode}><i /></div>
                  <span>{label}</span>
                </button>
              ))}
            </div>
          </div>
        </section>

        <section className="settings-section">
          <div>
            <h2>{c.about}</h2>
            <p className="settings-desc">{c.aboutHint}</p>
          </div>
          <dl className="about-dl settings-body">
            <dt>OpenLynx</dt>
            <dd><span className="about-brand"><OpenLynxMark />Personal AI Gateway</span></dd>
            <dt>{c.endpoint}</dt>
            <dd>{origin.replace(/^https?:\/\//, "")}</dd>
            <dt>{c.storage}</dt>
            <dd>{c.sqliteLocal}</dd>
          </dl>
        </section>
      </div>
    </section>
  );
}
