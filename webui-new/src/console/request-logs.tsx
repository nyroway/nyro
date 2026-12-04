import { useEffect, useRef, useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { ChevronRight, FileText, Grid2X2, Plug, Search, X } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { formatDuration } from "../lib/format";
import type { Locale } from "../lib/messages";
import { getLogs, type Filter, type RequestLog } from "./api";
import { count, type Copy } from "./copy";

interface Language { c: Copy; locale: Locale }

function protocol(log: RequestLog) {
  const names: Record<string, string> = {
    openai_chat: "Chat Completions", openai_responses: "Responses", openai_embedding: "Embeddings",
    anthropic: "Messages", gemini: "Gemini generateContent",
  };
  return names[log.protocol ?? ""] ?? log.protocol ?? "—";
}

function result(log: RequestLog, c: Copy) {
  const names: Record<string, string> = {
    complete: c.success, tool_error: c.toolError, error: c.error, cancelled: c.cancelled, timeout: c.timeout,
  };
  return names[log.outcome] ?? log.outcome;
}

function target(log: RequestLog) {
  return (log.kind === "mcp" ? log.service : log.model) ?? ("#" + log.id);
}

export function QueryError({ error, retry, c }: { error: Error; retry: () => void; c: Copy }) {
  return <div className="feedback" role="alert"><strong>{c.failed}</strong><p>{error.message}</p>
    <button type="button" className="button" onClick={retry}>{c.retry}</button></div>;
}

function Details({ log, c, locale, close }: Language & { log: RequestLog; close: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  const fields = [
    ["ID", "#" + log.id], [c.time, new Date(log.timestamp_ms).toLocaleString(locale)],
    [c.type, log.kind.toUpperCase()], [c.result, result(log, c)], [c.status, log.status || "—"],
    [c.duration, formatDuration(log.duration_ms)],
    ...(log.kind === "llm" ? [
      [c.model, log.model], [c.protocol, protocol(log)], [c.usage, log.usage_state],
      [c.input, count(log.input_tokens, locale)], [c.output, count(log.output_tokens, locale)],
      [c.total, count(log.total_tokens, locale)],
    ] : [[c.server, log.service], [c.method, log.method], [c.tool, log.tool]]),
  ];
  return <dialog ref={ref} className="drawer" aria-labelledby="detail-title"
    onCancel={event => { event.preventDefault(); close(); }}
    onClick={event => { if (event.target === event.currentTarget && event.clientX < event.currentTarget.getBoundingClientRect().left) close(); }}>
    <header><h2 id="detail-title">{c.details}</h2><button className="icon-button" onClick={close} aria-label={c.close}><X /></button></header>
    <div className="drawer-body"><dl>{fields.map(([name, value]) =>
      <div key={name}><dt>{name}</dt><dd>{value ?? "—"}</dd></div>)}</dl>
      {log.outcome === "tool_error" && log.status >= 200 && log.status < 300 && <p>{c.toolFailure}</p>}
      {log.usage_state === "missing" && <p>{c.missing}</p>}
      {log.usage_state === "partial" && <p>{c.partial}</p>}
    </div></dialog>;
}

export function LogTable({ rows, kind, c, locale, searched = false }: Language & {
  rows: RequestLog[]; kind: Filter; searched?: boolean;
}) {
  const [selected, select] = useState<RequestLog | null>(null);
  const titles = kind === "llm" ? [c.model, c.protocol, c.total] :
    kind === "mcp" ? [c.server, c.method, c.tool] : [c.target, c.type, c.operation];
  return <div className="panel">
    {rows.length ? <div className="table-scroll"><table>
      <thead><tr><th>{titles[0]}</th><th className="secondary-col">{titles[1]}</th><th className="optional-col">{titles[2]}</th>
        <th>{c.result}</th><th className="duration-col">{c.duration}</th><th><span className="visually-hidden">{c.details}</span></th></tr></thead>
      <tbody>{rows.map(log => {
        const isMcp = log.kind === "mcp";
        const Icon = isMcp ? Plug : Grid2X2;
        const time = new Date(log.timestamp_ms);
        return <tr key={log.id} onClick={() => select(log)}>
          <td><button className="target" aria-label={target(log)} onClick={event => { event.stopPropagation(); select(log); }}>
            <span className={"plate " + log.kind}><Icon /></span><span><strong>{target(log)}</strong>
              <small>{time.toLocaleString(locale, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}</small></span></button></td>
          <td className="secondary-col">{kind === "all" ? <span className="badge">{log.kind.toUpperCase()}</span> : isMcp ? log.method ?? "—" : protocol(log)}</td>
          <td className="optional-col">{kind === "llm" ? count(log.total_tokens, locale) : isMcp ? (log.tool ?? (kind === "all" ? log.method : null) ?? "—") : protocol(log)}</td>
          <td><span className={"outcome " + (log.outcome === "complete" ? "ok" : "issue")}>{result(log, c)} <small>{log.status || "—"}</small></span></td>
          <td className="duration-col">{formatDuration(log.duration_ms)}</td><td><ChevronRight aria-hidden="true" /></td>
        </tr>;
      })}</tbody></table></div> : <div className="feedback"><FileText /><strong>{searched ? c.noMatch : c.noRequests}</strong>{!searched && <p>{c.firstCall}</p>}</div>}
    {selected && <Details log={selected} c={c} locale={locale} close={() => select(null)} />}
  </div>;
}

const pageSize = 50;
export function Logs({ c, locale }: Language) {
  const [params] = useSearchParams();
  const requested = params.get("kind");
  const kind: Filter = requested === "llm" || requested === "mcp" ? requested : "all";
  const [search, setSearch] = useState("");
  const query = useInfiniteQuery({
    queryKey: ["console", "logs", kind], initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam, signal }) => getLogs(kind, pageSize + 1, pageParam, signal),
    getNextPageParam: page => page.length > pageSize ? page[pageSize - 1].id : undefined,
  });
  const rows = query.data?.pages.flatMap(page => page.slice(0, pageSize)) ?? [];
  const term = search.trim().toLowerCase();
  const filtered = term ? rows.filter(log =>
    [log.id, target(log), log.kind, log.protocol, protocol(log), log.tool, log.method, log.outcome, result(log, c), log.status]
      .some(value => value != null && String(value).toLowerCase().includes(term))) : rows;
  return <section className="list-page">
    <header className="page-heading"><h1>{c.requestsTitle}</h1><p>{c.requestsInfo}</p></header>
    <div className="toolbar">
      <label className="list-search"><Search /><input id="log-search" type="search" aria-label={c.search}
        placeholder={c.search} value={search} onChange={event => setSearch(event.target.value)} /></label>
      <nav className="filters" aria-label={c.type}>{(["all", "llm", "mcp"] as const).map(value =>
        <Link key={value} aria-current={value === kind ? "page" : undefined} to={value === "all" ? "/logs" : "/logs?kind=" + value}>
          {value === "all" ? c.all : value.toUpperCase()}</Link>)}</nav>
      {query.data && <small className="count">{(term ? c.matches : c.loaded).replace("{n}", count(filtered.length, locale))}</small>}
    </div>
    {query.isPending ? <p className="loading" role="status">{c.loading}</p>
      : query.isError && !query.isFetchNextPageError ? <QueryError error={query.error} retry={() => void query.refetch()} c={c} />
      : <><LogTable key={kind} rows={filtered} searched={!!term} c={c} locale={locale} kind={kind} />
        {query.isFetchNextPageError && <QueryError error={query.error} retry={() => void query.fetchNextPage()} c={c} />}
        {query.hasNextPage && !query.isFetchNextPageError && <button className="button load-more" disabled={query.isFetching} onClick={() => void query.fetchNextPage()}>
          {query.isFetchingNextPage ? c.loading : c.more}</button>}</>}
  </section>;
}
