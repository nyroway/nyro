import { useState, type ReactNode } from "react";
import { Copy as CopyIcon } from "lucide-react";
import type { Copy } from "./copy";
import { useToast } from "./toast-context";

type LlmSnip = "cURL" | "Python" | "Claude Code" | "Codex CLI";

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

export function LlmSnippetBox({
  origin,
  model,
  c,
  tabs = ["cURL", "Python", "Claude Code", "Codex CLI"],
}: {
  origin: string;
  model: string;
  c: Copy;
  tabs?: readonly LlmSnip[];
}) {
  const [llmTab, setLlmTab] = useState<LlmSnip>(tabs[0]);
  const notify = useToast();
  const snippet = renderLlmSnippet(llmTab, origin, model);
  return (
    <div className="code-box">
      <div className="code-tabs" role="tablist" aria-label={c.clientSnippets}>
        {tabs.map(tab => (
          <button key={tab} type="button" role="tab" aria-selected={llmTab === tab} onClick={() => setLlmTab(tab)}>
            {tab}
          </button>
        ))}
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
  );
}
