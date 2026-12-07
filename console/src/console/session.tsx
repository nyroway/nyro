import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";
import { ConsoleApiError, getSession, loginRequiredEvent, signIn, type Session } from "./api";
import { OpenLynxWordmark } from "./brand-logo";
import type { Copy } from "./copy";

const sessionKey = ["console-session"] as const;
const signedOut: Session = { password_set: true, authenticated: false };
const sessionChannel = typeof BroadcastChannel === "undefined" ? null : new BroadcastChannel("openlynx.console.session");

function replaceSession(client: QueryClient, session: Session) {
  // A status read started before the cookie changed may still be in flight.
  void client.cancelQueries({ queryKey: sessionKey });
  client.setQueryData(sessionKey, session);
}

function WorkspaceCache({ children }: { children: ReactNode }) {
  const [client] = useState(() => new QueryClient({
    defaultOptions: {
      queries: {
        // A browser offline event can leave the local gateway reachable.
        networkMode: "always",
        retry: (count, error) => count < 1 && !(error instanceof ConsoleApiError && error.status === 401),
      },
    },
  }));
  useEffect(() => () => client.clear(), [client]);
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

function Login({ c, onSuccess }: { c: Copy; onSuccess: (session: Session) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"incorrectPassword" | "signInFailed" | null>(null);
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = event.currentTarget;
    const password = String(new FormData(form).get("password"));
    setBusy(true);
    setError(null);
    try {
      const session = await signIn(password);
      form.reset();
      onSuccess(session);
    } catch (cause) {
      setError(cause instanceof ConsoleApiError && cause.code === "invalid_credentials" ? "incorrectPassword" : "signInFailed");
    } finally {
      setBusy(false);
    }
  }
  return (
    <form onSubmit={submit} className="login-form" aria-labelledby="login-heading">
      <h1 id="login-heading">{c.signInTitle}</h1>
      <fieldset className="resource-fields" disabled={busy}>
        <label>
          {c.consolePassword}
          <input
            name="password"
            type="password"
            autoComplete="current-password"
            required
            aria-invalid={error === "incorrectPassword"}
            aria-describedby={error ? "login-error" : undefined}
            onChange={() => setError(null)}
          />
        </label>
        {error && <p id="login-error" className="form-error" role="alert">{c[error]}</p>}
        <button type="submit" className="button primary">{c.signIn}</button>
      </fieldset>
    </form>
  );
}

export function SessionGate({ c, language, children }: {
  c: Copy; language: ReactNode; children: (session: Session, endSession: (passwordSet: boolean) => void) => ReactNode;
}) {
  const client = useQueryClient();
  const query = useQuery({
    queryKey: sessionKey,
    queryFn: ({ signal }) => getSession(signal),
    retry: false,
    networkMode: "always",
    refetchInterval: 60_000,
    refetchOnWindowFocus: "always",
  });
  const endSession = useCallback((passwordSet: boolean) => {
    replaceSession(client, { password_set: passwordSet, authenticated: false });
    sessionChannel?.postMessage(passwordSet ? "signed-out" : "password-cleared");
  }, [client]);

  useEffect(() => {
    const lock = () => endSession(true);
    const recheck = () => { void client.invalidateQueries({ queryKey: sessionKey }); };
    const otherTabChanged = ({ data }: MessageEvent) => {
      if (data === "signed-out") replaceSession(client, signedOut);
      if (data === "signed-in" || data === "password-cleared") recheck();
    };
    sessionChannel?.addEventListener("message", otherTabChanged);
    const restore = (event: PageTransitionEvent) => { if (event.persisted) window.location.reload(); };
    window.addEventListener(loginRequiredEvent, lock);
    window.addEventListener("focus", recheck);
    window.addEventListener("pageshow", restore);
    return () => {
      sessionChannel?.removeEventListener("message", otherTabChanged);
      window.removeEventListener(loginRequiredEvent, lock);
      window.removeEventListener("focus", recheck);
      window.removeEventListener("pageshow", restore);
    };
  }, [client, endSession]);

  const session = query.data;
  const allowed = !query.isError && session && (session.password_set === false || session.authenticated === true);
  useEffect(() => { if (!allowed) document.title = c.signIn + " · OpenLynx"; }, [allowed, c.signIn]);
  if (allowed) return <WorkspaceCache key={session.password_set ? "protected" : "open"}>{children(session, endSession)}</WorkspaceCache>;

  return (
    <div className="session-page">
      <header>
        <div className="brand-link" aria-label="OpenLynx"><OpenLynxWordmark /></div>
        {language}
      </header>
      <main>
        {query.isError ? (
          <div className="session-feedback" role="alert">
            <p>{c.sessionUnavailable}</p>
            <button className="button" onClick={() => void query.refetch()}>{c.retry}</button>
          </div>
        ) : query.isPending ? (
          <p className="loading" role="status">{c.loading}</p>
        ) : (
          <Login
            c={c}
            onSuccess={next => {
              replaceSession(client, next);
              sessionChannel?.postMessage("signed-in");
            }}
          />
        )}
      </main>
    </div>
  );
}
