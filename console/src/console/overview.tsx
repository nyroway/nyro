import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity, Check, ChevronRight, Copy as CopyIcon, Grid2X2, KeyRound, Plug, Shield, Zap,
} from "lucide-react";
import { Link } from "react-router-dom";
import type { Locale } from "../lib/messages";
import { getActivity, getResources } from "./api";
import { count, type Copy } from "./copy";
import { LogTable, QueryError } from "./request-logs";
import { modelName } from "./resource-fields";
import { useToast } from "./toast-context";

type LlmSnip = "cURL" | "Python" | "Claude Code" | "Codex CLI";
type McpSnip = "Cursor / Claude" | "cURL";

function CopyEndpoint({ address, c }: { address: string; c: Copy }) {
  const [state, setState] = useState<"idle" | "copied" | "manual">("idle");
  const notify = useToast();
  async function copy() {
    try {
      await navigator.clipboard.writeText(address);
      setState("copied");
      notify(c.copied);
    } catch {
      setState("manual");
    }
  }
  return (
    <>
      <button type="button" className="button sm" onClick={copy}>
        {state === "copied" ? <Check /> : <CopyIcon />}
        {state === "copied" ? c.copied : c.copy}
      </button>
      {state === "manual" && <span role="status">{c.copyManually}</span>}
    </>
  );
}

function renderLlmSnippet(tab: LlmSnip, origin: string, model: string): { text: string; node: ReactNode } {
  const key = "$OPENLYNX_KEY";
  if (tab === "Python") {
    const text = `from openai import OpenAI\n\nclient = OpenAI(base_url="${origin}/v1", api_key="${key}")\nreply = client.chat.completions.create(\n    model="${model}",\n    messages=[{"role": "user", "content": "Hello"}],\n)`;
    return {
      text,
      node: (
        <>
          <span className="t-k">from</span> openai <span className="t-k">import</span> OpenAI{"\n\n"}
          client = <span className="t-f">OpenAI</span>(base_url=<span className="t-s">"{origin}/v1"</span>, api_key=<span className="t-s">"<span className="t-v">{key}</span>"</span>){"\n"}
          reply = client.chat.completions.<span className="t-f">create</span>({"\n"}
          {"    "}model=<span className="t-s">"{model}"</span>,{"\n"}
          {"    "}messages=[&#123;<span className="t-s">"role"</span>: <span className="t-s">"user"</span>, <span className="t-s">"content"</span>: <span className="t-s">"Hello"</span>&#125;],{"\n"})
        </>
      ),
    };
  }
  if (tab === "Claude Code") {
    const text = `export ANTHROPIC_BASE_URL=${origin}\nexport ANTHROPIC_AUTH_TOKEN=${key}\nclaude --model ${model}`;
    return {
      text,
      node: (
        <>
          <span className="t-k">export</span> ANTHROPIC_BASE_URL=<span className="t-s">{origin}</span>{"\n"}
          <span className="t-k">export</span> ANTHROPIC_AUTH_TOKEN=<span className="t-v">{key}</span>{"\n"}
          <span className="t-f">claude</span> <span className="t-k">--model</span> {model}
        </>
      ),
    };
  }
  if (tab === "Codex CLI") {
    const text = `[model_providers.openlynx]\nname = "OpenLynx"\nbase_url = "${origin}/v1"\nenv_key = "OPENLYNX_KEY"`;
    return {
      text,
      node: (
        <>
          <span className="t-k">[model_providers.openlynx]</span>{"\n"}
          name = <span className="t-s">"OpenLynx"</span>{"\n"}
          base_url = <span className="t-s">"{origin}/v1"</span>{"\n"}
          env_key = <span className="t-s">"OPENLYNX_KEY"</span>
        </>
      ),
    };
  }
  const text = `curl ${origin}/v1/chat/completions \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model": "${model}", "messages": [{"role": "user", "content": "Hello"}]}'`;
  return {
    text,
    node: (
      <>
        <span className="t-f">curl</span> {origin}/v1/chat/completions \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
        {"  "}<span className="t-k">-d</span> <span className="t-s">'{`{"model": "${model}", "messages": [{"role": "user", "content": "Hello"}]}`}'</span>
      </>
    ),
  };
}

function renderMcpSnippet(tab: McpSnip, origin: string, server: string): { text: string; node: ReactNode } {
  const endpoint = `${origin}/mcp/${encodeURIComponent(server)}`;
  const key = "$OPENLYNX_KEY";
  if (tab === "cURL") {
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"jsonrpc": "2.0", "id": 1, "method": "tools/list"}'`;
    return {
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{`{"jsonrpc": "2.0", "id": 1, "method": "tools/list"}`}'</span>
        </>
      ),
    };
  }
  const text = `{\n  "mcpServers": {\n    "${server}": {\n      "url": "${endpoint}",\n      "headers": { "Authorization": "Bearer ${key}" }\n    }\n  }\n}`;
  return {
    text,
    node: (
      <>
        &#123;{"\n"}
        {"  "}<span className="t-s">"mcpServers"</span>: &#123;{"\n"}
        {"    "}<span className="t-s">"{server}"</span>: &#123;{"\n"}
        {"      "}<span className="t-s">"url"</span>: <span className="t-s">"{endpoint}"</span>,{"\n"}
        {"      "}<span className="t-s">"headers"</span>: &#123; <span className="t-s">"Authorization"</span>: <span className="t-s">"Bearer <span className="t-v">{key}</span>"</span> &#125;{"\n"}
        {"    "}&#125;{"\n"}
        {"  "}&#125;{"\n"}&#125;
      </>
    ),
  };
}

export function Overview({ c, locale, passwordSet }: { c: Copy; locale: Locale; passwordSet: boolean }) {
  const [kind, setKind] = useState<"llm" | "mcp">("llm");
  const [server, setServer] = useState("");
  const [llmTab, setLlmTab] = useState<LlmSnip>("cURL");
  const [mcpTab, setMcpTab] = useState<McpSnip>("Cursor / Claude");
  const notify = useToast();

  const resources = useQuery({ queryKey: ["console", "resources"], queryFn: ({ signal }) => getResources(signal) });
  const activity = useQuery({ queryKey: ["console", "activity"], queryFn: ({ signal }) => getActivity(signal), refetchInterval: 15_000 });

  const servers = resources.data?.servers ?? [];
  const current = servers.includes(server) ? server : servers[0];
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const address = kind === "llm" ? origin + "/v1" : current ? origin + "/mcp/" + encodeURIComponent(current) : null;
  const sampleModel = resources.data?.firstModel ? modelName(resources.data.firstModel).name : "your-model";

  const snippet = kind === "llm"
    ? renderLlmSnippet(llmTab, origin, sampleModel)
    : renderMcpSnippet(mcpTab, origin, current ?? "your-server");

  const steps = [
    { done: (resources.data?.providers ?? 0) > 0, label: c.stepProvider, to: "/models/providers", meta: resources.data?.providers ? count(resources.data.providers, locale) : undefined },
    { done: (resources.data?.models ?? 0) > 0, label: c.stepModel, to: "/models", meta: resources.data?.models ? count(resources.data.models, locale) : undefined },
    { done: (resources.data?.keys ?? 0) > 0, label: c.stepKey, to: "/keys", meta: resources.data?.keys ? count(resources.data.keys, locale) : undefined },
    { done: (activity.data?.summary.requests ?? 0) > 0, label: c.stepRequest, to: "/logs" },
    { done: passwordSet, label: c.stepPassword, to: "/settings" },
  ];
  const doneCount = steps.filter(step => step.done).length;
  const nextIndex = steps.findIndex(step => !step.done);
  const ringCircumference = 119.4;
  const ringOffset = ringCircumference * (1 - doneCount / steps.length);

  return (
    <div className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.title}</h1>
          <p>{c.intro}</p>
        </div>
        {resources.data && (
          <div className="shortcuts">
            <Link to="/models"><Grid2X2 />{c.models}<small>{count(resources.data.models, locale)}</small></Link>
            <Link to="/mcps"><Plug />MCP<small>{count(servers.length, locale)}</small></Link>
            <Link to="/keys"><KeyRound />{c.keys}<small>{count(resources.data.keys, locale)}</small></Link>
          </div>
        )}
      </header>

      <div className="ov-grid">
        <section className="card c8" aria-label={c.endpoint}>
          <div className="connect-top">
            <div className="switch" role="group" aria-label={c.endpoint}>
              <button type="button" aria-pressed={kind === "llm"} onClick={() => setKind("llm")}>
                <Grid2X2 />{c.llmGateway}
              </button>
              <button type="button" aria-pressed={kind === "mcp"} onClick={() => setKind("mcp")}>
                <Plug />{c.mcpGateway}
              </button>
            </div>
            {kind === "mcp" && servers.length > 0 ? (
              <select value={current} onChange={e => setServer(e.target.value)} aria-label={c.server}>
                {servers.map(id => <option key={id}>{id}</option>)}
              </select>
            ) : (
              <small style={{ color: "var(--text-3)", fontSize: "12px" }}>{kind === "llm" ? c.openaiBase : c.mcpEndpoint}</small>
            )}
          </div>

          <div className="endpoint-row">
            <div className="address">
              {address ?? (resources.isError ? c.failed : resources.isPending ? c.loading : c.noServers)}
            </div>
            {address && <CopyEndpoint key={address} address={address} c={c} />}
          </div>

          <div className="proto-chips">
            {kind === "llm" ? (
              ["OpenAI Chat", "OpenAI Responses", "Anthropic Messages", "Gemini", "Embeddings"].map(p => (
                <span key={p} className="chip">{p}</span>
              ))
            ) : (
              <>
                <span className="chip">Streamable HTTP</span>
                {servers.slice(0, 4).map(id => <span key={id} className="chip mono">{id}</span>)}
              </>
            )}
          </div>

          <div className="code-box">
            <div className="code-tabs" role="tablist" aria-label={c.clientSnippets}>
              {kind === "llm" ? (
                (["cURL", "Python", "Claude Code", "Codex CLI"] as const).map(tab => (
                  <button key={tab} type="button" role="tab" aria-selected={llmTab === tab} onClick={() => setLlmTab(tab)}>
                    {tab}
                  </button>
                ))
              ) : (
                (["Cursor / Claude", "cURL"] as const).map(tab => (
                  <button key={tab} type="button" role="tab" aria-selected={mcpTab === tab} onClick={() => setMcpTab(tab)}>
                    {tab}
                  </button>
                ))
              )}
              <button
                type="button"
                className="icon-button sm copy-snip"
                aria-label={c.copySnippet}
                onClick={() => {
                  navigator.clipboard?.writeText(snippet.text).then(() => notify(c.snippetCopied)).catch(() => {});
                }}
              >
                <CopyIcon />
              </button>
            </div>
            <pre>{snippet.node}</pre>
          </div>
        </section>

        <section className="card c4">
          <div className="setup-card">
            <div className="setup-top">
              <svg className="setup-ring" viewBox="0 0 46 46" aria-hidden="true">
                <circle cx="23" cy="23" r="19" stroke="var(--surface-3)" />
                <circle
                  cx="23"
                  cy="23"
                  r="19"
                  stroke="var(--accent)"
                  strokeLinecap="round"
                  strokeDasharray={ringCircumference}
                  strokeDashoffset={ringOffset}
                  transform="rotate(-90 23 23)"
                />
                <text x="23" y="27" textAnchor="middle" fontSize="11.5" fontFamily="var(--mono)" fill="currentColor">
                  {doneCount}/{steps.length}
                </text>
              </svg>
              <div>
                <h2>{c.setupTitle}</h2>
                <p>
                  {doneCount === steps.length
                    ? c.setupComplete
                    : c.setupProgress.replace("{done}", String(doneCount)).replace("{total}", String(steps.length))}
                </p>
              </div>
            </div>
            <ol className="setup-steps">
              {steps.map((step, i) => (
                <li key={step.label} style={{ padding: 0 }}>
                  <Link
                    to={step.to}
                    className={step.done ? "step-done" : i === nextIndex ? "step-next" : undefined}
                    style={{ width: "100%" }}
                  >
                    <span className="step-mark">{step.done && <Check />}</span>
                    <span className="step-label">{step.label}</span>
                    <span className="step-meta">
                      {step.done ? (step.meta ?? c.stepDone) : (
                        <>
                          {c.stepSetUp}
                          <ChevronRight />
                        </>
                      )}
                    </span>
                  </Link>
                </li>
              ))}
            </ol>
          </div>
        </section>

        {resources.isError && (
          <div className="card c12">
            <QueryError error={resources.error} retry={() => void resources.refetch()} c={c} />
          </div>
        )}

        <section className="card c12">
          <div className="card-head">
            <div>
              <h2>{c.activity}</h2>
            </div>
            {activity.data && (
              <small>{activity.data.days === 1 ? c.oneDay : c.days.replace("{n}", count(activity.data.days, locale))}</small>
            )}
          </div>
          {activity.isPending ? (
            <p className="loading" role="status">{c.loading}</p>
          ) : activity.isError ? (
            <QueryError error={activity.error} retry={() => void activity.refetch()} c={c} />
          ) : (
            <dl className="stats">
              <div>
                <dt><Activity />{c.requests}</dt>
                <dd>{count(activity.data.summary.requests, locale)}</dd>
              </div>
              <div>
                <dt><Shield />{c.measured}</dt>
                <dd>{count(activity.data.summary.requests_with_usage, locale)}</dd>
              </div>
              <div>
                <dt><Zap />{c.tokens}</dt>
                <dd>{count(activity.data.summary.total_tokens, locale)}</dd>
              </div>
            </dl>
          )}
        </section>

        {activity.data && (
          <section className="card c12">
            <div className="card-head">
              <h2>{c.recent}</h2>
              <Link className="quiet" to="/logs">{c.viewLogs}<ChevronRight /></Link>
            </div>
            <LogTable rows={activity.data.recent} c={c} locale={locale} kind="all" embedded />
          </section>
        )}
      </div>
    </div>
  );
}
