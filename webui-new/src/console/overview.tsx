import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Check, ChevronRight, Copy as CopyIcon, Grid2X2, KeyRound, Link2, Plug } from "lucide-react";
import { Link } from "react-router-dom";
import type { Locale } from "../lib/messages";
import { getResources, getActivity } from "./api";
import { count, type Copy } from "./copy";
import { LogTable, QueryError } from "./request-logs";

function CopyEndpoint({ address, c }: { address: string; c: Copy }) {
  const [state, setState] = useState<"idle" | "copied" | "manual">("idle");
  async function copy() {
    try {
      await navigator.clipboard.writeText(address);
      setState("copied");
    } catch {
      setState("manual");
    }
  }
  return <><button className="button copy-button" onClick={copy}>{state === "copied" ? <Check /> : <CopyIcon />}
    {state === "copied" ? c.copied : c.copy}</button>{state === "manual" && <span role="status">{c.copyManually}</span>}</>;
}

export function Overview({ c, locale }: { c: Copy; locale: Locale }) {
  const [kind, setKind] = useState<"llm" | "mcp">("llm");
  const [server, setServer] = useState("");
  const resources = useQuery({ queryKey: ["console", "resources"], queryFn: ({ signal }) => getResources(signal) });
  const activity = useQuery({ queryKey: ["console", "activity"], queryFn: ({ signal }) => getActivity(signal), refetchInterval: 15_000 });
  const servers = resources.data?.servers ?? [];
  const current = servers.includes(server) ? server : servers[0];
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const address = kind === "llm" ? origin + "/v1" : current ? origin + "/mcp/" + encodeURIComponent(current) : null;
  return <div className="home">
    <header className="intro"><h1>{c.title}</h1><p>{c.intro}</p></header>
    <section className="connection" aria-label={c.endpoint}>
      <div className="connection-head"><div className="switch" role="group" aria-label={c.endpoint}>
        <button aria-pressed={kind === "llm"} onClick={() => setKind("llm")}>{c.llmGateway}</button>
        <button aria-pressed={kind === "mcp"} onClick={() => setKind("mcp")}>{c.mcpGateway}</button></div>
        {kind === "mcp" && servers.length ? <select value={current} onChange={e => setServer(e.target.value)} aria-label={c.server}>
          {servers.map(id => <option key={id}>{id}</option>)}</select> : <small>{c.endpoint}</small>}</div>
      <div className="address">{address ?? (resources.isError ? c.failed : resources.isPending ? c.loading : c.noServers)}</div>
      <div className="connection-foot"><span><Link2 />{kind === "llm" ? c.openaiBase : c.mcpEndpoint}</span>
        {address && <CopyEndpoint key={address} address={address} c={c} />}</div>
    </section>
    {resources.isError ? <QueryError error={resources.error} retry={() => void resources.refetch()} c={c} /> :
      resources.data && <div className="shortcuts">
        <Link to="/models"><Grid2X2 />{c.models}<small>{count(resources.data.models, locale)}</small></Link>
        <Link to="/mcps"><Plug />MCP<small>{count(servers.length, locale)}</small></Link>
        <Link to="/keys"><KeyRound />{c.keys}<small>{count(resources.data.keys, locale)}</small></Link>
      </div>}
    <section className="activity">
      <div className="section-heading"><h2>{c.activity}</h2>
        {activity.data && <small>{activity.data.days === 1 ? c.oneDay : c.days.replace("{n}", count(activity.data.days, locale))}</small>}</div>
      {activity.isPending ? <p className="loading" role="status">{c.loading}</p> :
        activity.isError ? <QueryError error={activity.error} retry={() => void activity.refetch()} c={c} /> :
        <><dl className="stats">{[
          [c.requests, count(activity.data.summary.requests, locale)],
          [c.measured, count(activity.data.summary.requests_with_usage, locale)],
          [c.tokens, count(activity.data.summary.total_tokens, locale)],
        ].map(([name, value]) => <div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}</dl>
          <div className="section-heading recent"><h2>{c.recent}</h2><Link className="quiet" to="/logs">{c.viewLogs}<ChevronRight /></Link></div>
          <LogTable rows={activity.data.recent} c={c} locale={locale} kind="all" /></>}
    </section></div>;
}
