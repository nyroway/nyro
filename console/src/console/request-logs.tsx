import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { ChevronRight, FileText, Search } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { formatDuration } from "../lib/format";
import type { Locale } from "../lib/messages";
import { getLogs, type Filter, type RequestLog } from "./api";
import { count, type Copy } from "./copy";
import { Drawer } from "./drawer";
import { ProviderTile } from "./provider-logo";

interface Language { c: Copy; locale: Locale }

function protocol(log: RequestLog) {
  const names: Record<string, string> = {
    openai_chat: "Chat Completions",
    openai_responses: "Responses",
    openai_embedding: "Embeddings",
    anthropic: "Messages",
    gemini: "Gemini generateContent",
  };
  return names[log.protocol ?? ""] ?? log.protocol ?? "—";
}

function result(log: RequestLog, c: Copy) {
  const names: Record<string, string> = {
    complete: c.success,
    tool_error: c.toolError,
    error: c.error,
    cancelled: c.cancelled,
    timeout: c.timeout,
  };
  return names[log.outcome] ?? log.outcome;
}

function outcomeTone(outcome: string) {
  if (outcome === "complete") return "ok";
  if (outcome === "tool_error") return "warn";
  if (outcome === "cancelled") return "";
  return "err";
}

function target(log: RequestLog) {
  return (log.kind === "mcp" ? log.service : log.model) ?? ("#" + log.id);
}

export function QueryError({ error, retry, c }: { error: Error; retry: () => void; c: Copy }) {
  return (
    <div className="feedback" role="alert">
      <strong>{c.failed}</strong>
      <p>{error.message}</p>
      <button type="button" className="button" onClick={retry}>{c.retry}</button>
    </div>
  );
}

function Details({ log, c, locale, close }: Language & { log: RequestLog; close: () => void }) {
  const fields: [string, string | number | null][] = [
    ["ID", "#" + log.id],
    [c.time, new Date(log.timestamp_ms).toLocaleString(locale)],
    [c.type, log.kind.toUpperCase()],
    [c.result, result(log, c)],
    [c.status, log.status || "—"],
    [c.duration, formatDuration(log.duration_ms)],
    ...(log.kind === "llm" ? [
      [c.model, log.model] as [string, string | null],
      [c.protocol, protocol(log)] as [string, string],
      [c.usage, log.usage_state] as [string, string | null],
      [c.input, count(log.input_tokens, locale)] as [string, string],
      [c.output, count(log.output_tokens, locale)] as [string, string],
      [c.total, count(log.total_tokens, locale)] as [string, string],
    ] : [
      [c.server, log.service] as [string, string | null],
      [c.method, log.method] as [string, string | null],
      [c.tool, log.tool] as [string, string | null],
    ]),
  ];
  const hasSplit = log.kind === "llm" && log.input_tokens !== null && log.output_tokens !== null && (log.input_tokens + log.output_tokens) > 0;
  return (
    <Drawer title={c.details} closeLabel={c.close} onClose={close}>
      <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
        <ProviderTile provider={target(log)} kind={log.kind === "mcp" ? "mcp" : "model"} />
        <strong className="mono" style={{ fontSize: "14px", overflowWrap: "anywhere" }}>{target(log)}</strong>
        <span className={"chip " + outcomeTone(log.outcome)} style={{ marginLeft: "auto" }}>
          <i />{result(log, c)}
        </span>
      </div>
      {hasSplit && (
        <div className="token-viz">
          <div className="tokbar" aria-hidden="true">
            <i style={{ flex: log.input_tokens! }} />
            <i style={{ flex: Math.max(log.output_tokens!, (log.input_tokens! || 1) * 0.02) }} />
          </div>
          <div className="tokleg">
            <span><i style={{ background: "var(--series-2)" }} />{c.input}: <strong className="mono">{count(log.input_tokens, locale)}</strong></span>
            <span><i style={{ background: "var(--accent)" }} />{c.output}: <strong className="mono">{count(log.output_tokens, locale)}</strong></span>
          </div>
        </div>
      )}
      <dl>
        {fields.map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value ?? "—"}</dd>
          </div>
        ))}
      </dl>
      {log.outcome === "tool_error" && log.status >= 200 && log.status < 300 && <p className="form-error" style={{ background: "var(--warn-soft)", color: "var(--warn)" }}>{c.toolFailure}</p>}
      {log.usage_state === "missing" && <p style={{ fontSize: "12.5px", color: "var(--text-3)" }}>{c.missing}</p>}
      {log.usage_state === "partial" && <p style={{ fontSize: "12.5px", color: "var(--text-3)" }}>{c.partial}</p>}
    </Drawer>
  );
}

export function LogTable({ rows, kind, c, locale, searched = false, embedded = false }: Language & {
  rows: RequestLog[]; kind: Filter; searched?: boolean; embedded?: boolean;
}) {
  const [selected, select] = useState<RequestLog | null>(null);
  const titles = kind === "llm" ? [c.model, c.protocol, c.total] :
    kind === "mcp" ? [c.server, c.method, c.tool] : [c.target, c.type, c.operation];
  const content = rows.length ? (
    <div className="table-scroll">
      <table>
        <thead>
          <tr>
            <th>{titles[0]}</th>
            <th className="secondary-col">{titles[1]}</th>
            <th className="optional-col">{titles[2]}</th>
            <th>{c.result}</th>
            <th className="duration-col">{c.duration}</th>
            <th><span className="visually-hidden">{c.details}</span></th>
          </tr>
        </thead>
        <tbody>
          {rows.map(log => {
            const isMcp = log.kind === "mcp";
            const time = new Date(log.timestamp_ms);
            const durPct = Math.min(100, Math.max(4, log.duration_ms / 60));
            return (
              <tr key={log.id} onClick={() => select(log)}>
                <td>
                  <button
                    type="button"
                    className="target"
                    aria-label={target(log)}
                    onClick={event => { event.stopPropagation(); select(log); }}
                  >
                    <ProviderTile provider={target(log)} kind={isMcp ? "mcp" : "model"} size="sm" />
                    <span>
                      <strong className="mono">{target(log)}</strong>
                      <small>{time.toLocaleString(locale, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}</small>
                    </span>
                  </button>
                </td>
                <td className="secondary-col">
                  {kind === "all" ? (
                    <span className="chip mono">{log.kind.toUpperCase()}</span>
                  ) : isMcp ? (
                    <span className="mono" style={{ color: "var(--text-2)" }}>{log.method ?? "—"}</span>
                  ) : (
                    <span style={{ color: "var(--text-2)" }}>{protocol(log)}</span>
                  )}
                </td>
                <td className="optional-col">
                  {kind === "llm" ? (
                    <span className="mono num" style={{ color: "var(--text-2)" }}>{count(log.total_tokens, locale)}</span>
                  ) : isMcp ? (
                    <span className="mono" style={{ color: "var(--text-2)" }}>{log.tool ?? (kind === "all" ? log.method : null) ?? "—"}</span>
                  ) : (
                    <span style={{ color: "var(--text-2)" }}>{protocol(log)}</span>
                  )}
                </td>
                <td>
                  <span className={"chip " + outcomeTone(log.outcome)}>
                    <i />{result(log, c)} {log.status ? <span className="mono">· {log.status}</span> : "—"}
                  </span>
                </td>
                <td className="duration-col">
                  <span className={"dur-cell" + (log.duration_ms > 5000 ? " slow" : "")}>
                    <span className="dur-bar" aria-hidden="true"><b style={{ width: `${durPct}%` }} /></span>
                    {formatDuration(log.duration_ms)}
                  </span>
                </td>
                <td><ChevronRight aria-hidden="true" /></td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  ) : (
    <div className="feedback">
      <FileText />
      <strong>{searched ? c.noMatch : c.noRequests}</strong>
      {!searched && <p>{c.firstCall}</p>}
    </div>
  );

  return (
    <>
      {embedded ? content : <div className="panel">{content}</div>}
      {selected && <Details log={selected} c={c} locale={locale} close={() => select(null)} />}
    </>
  );
}

const pageSize = 50;
export function Logs({ c, locale }: Language) {
  const [params] = useSearchParams();
  const requested = params.get("kind");
  const kind: Filter = requested === "llm" || requested === "mcp" ? requested : "all";
  const [search, setSearch] = useState("");
  const [failedOnly, setFailedOnly] = useState(false);

  const query = useInfiniteQuery({
    queryKey: ["console", "logs", kind],
    initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam, signal }) => getLogs(kind, pageSize + 1, pageParam, signal),
    getNextPageParam: page => page.length > pageSize ? page[pageSize - 1].id : undefined,
  });
  const rows = query.data?.pages.flatMap(page => page.slice(0, pageSize)) ?? [];
  const term = search.trim().toLowerCase();
  const filtered = rows.filter(log => {
    if (failedOnly && log.outcome === "complete") return false;
    if (!term) return true;
    return [log.id, target(log), log.kind, log.protocol, protocol(log), log.tool, log.method, log.outcome, result(log, c), log.status]
      .some(value => value != null && String(value).toLowerCase().includes(term));
  });

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.requestsTitle}</h1>
          <p>{c.requestsInfo}</p>
        </div>
      </header>
      <div className="toolbar">
        <label className="list-search">
          <Search />
          <input
            id="log-search"
            type="search"
            aria-label={c.search}
            placeholder={c.search}
            value={search}
            onChange={event => setSearch(event.target.value)}
          />
        </label>
        <nav className="filters" aria-label={c.type}>
          {(["all", "llm", "mcp"] as const).map(value => (
            <Link key={value} aria-current={value === kind ? "page" : undefined} to={value === "all" ? "/logs" : "/logs?kind=" + value}>
              {value === "all" ? c.all : value.toUpperCase()}
            </Link>
          ))}
        </nav>
        <div className="filters" role="group" aria-label={c.result}>
          <button type="button" aria-pressed={!failedOnly} onClick={() => setFailedOnly(false)}>{c.allOutcomes}</button>
          <button type="button" aria-pressed={failedOnly} onClick={() => setFailedOnly(true)}>{c.failedOnly}</button>
        </div>
        {query.data && (
          <small className="toolbar-meta">
            {(term || failedOnly ? c.matches : c.loaded).replace("{n}", count(filtered.length, locale))}
          </small>
        )}
      </div>
      {query.isPending ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : query.isError && !query.isFetchNextPageError ? (
        <QueryError error={query.error} retry={() => void query.refetch()} c={c} />
      ) : (
        <>
          <LogTable key={kind} rows={filtered} searched={Boolean(term || failedOnly)} c={c} locale={locale} kind={kind} />
          {query.isFetchNextPageError && <QueryError error={query.error} retry={() => void query.fetchNextPage()} c={c} />}
          {query.hasNextPage && !query.isFetchNextPageError && (
            <button
              type="button"
              className="button load-more"
              disabled={query.isFetching}
              onClick={() => void query.fetchNextPage()}
            >
              {query.isFetchingNextPage ? c.loading : c.more}
            </button>
          )}
        </>
      )}
    </section>
  );
}
