import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity, Check, ChevronRight, Copy as CopyIcon, Grid2X2, KeyRound, Shield, Zap,
} from "lucide-react";
import { Link } from "react-router-dom";
import type { Locale } from "../lib/messages";
import { getActivity, getResources } from "./api";
import { count, type Copy } from "./copy";
import { LlmSnippetBox } from "./llm-snippet";
import { LogTable, QueryError } from "./request-logs";
import { useToast } from "./toast-context";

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

export function Overview({ c, locale, passwordSet }: { c: Copy; locale: Locale; passwordSet: boolean }) {
  const resources = useQuery({ queryKey: ["console", "resources"], queryFn: ({ signal }) => getResources(signal) });
  const activity = useQuery({ queryKey: ["console", "activity"], queryFn: ({ signal }) => getActivity(signal), refetchInterval: 15_000 });

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const address = origin + "/v1";
  const sampleModel = resources.data?.firstModel ?? "your-model";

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
            <Link to="/keys"><KeyRound />{c.keys}<small>{count(resources.data.keys, locale)}</small></Link>
          </div>
        )}
      </header>

      <div className="ov-grid">
        <section className="card c8" aria-label={c.endpoint}>
          <div className="connect-top">
            <h2><Grid2X2 />{c.llmGateway}</h2>
            <small>{c.openaiBase}</small>
          </div>

          <div className="endpoint-row">
            <div className="address">{address}</div>
            <CopyEndpoint address={address} c={c} />
          </div>

          <div className="proto-chips">
            {["OpenAI Chat", "OpenAI Responses", "Anthropic Messages", "Gemini", "Embeddings"].map(p => (
              <span key={p} className="chip">{p}</span>
            ))}
          </div>

          <LlmSnippetBox origin={origin} model={sampleModel} c={c} />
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
            <LogTable rows={activity.data.recent} c={c} locale={locale} embedded />
          </section>
        )}
      </div>
    </div>
  );
}
