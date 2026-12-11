import { useEffect, useState } from "react";
import { Box, Plug, Terminal } from "lucide-react";

const iconModules = import.meta.glob("../assets/icons/*.svg", {
  query: "?raw",
  import: "default",
}) as Record<string, () => Promise<string>>;

const loaderMap = new Map<string, () => Promise<string>>();
for (const [path, loader] of Object.entries(iconModules)) {
  const match = path.match(/\/([^/]+)\.svg$/);
  if (match?.[1]) loaderMap.set(match[1].toLowerCase(), loader);
}

const ALIASES = new Map(Object.entries({
  claude: "anthropic",
  chatgpt: "openai",
  gpt: "openai",
  googleai: "google",
  googleapis: "google",
  google_gemini: "gemini",
  tongyi: "qwen",
  dashscope: "qwen",
  alibaba: "qwen",
  bailian: "qwen",
  moonshot: "kimi",
  moonshotai: "kimi",
  zhipuai: "zhipu",
  glm: "zhipu",
  chatglm: "zhipu",
  hunyuan: "tencent",
  volcengine: "doubao",
  ark: "doubao",
  x_ai: "xai",
  grok: "xai",
  githubcopilot: "github",
  modelscope: "modelscope-color",
  aihubmix: "aihubmix-color",
  longcat: "longcat-color",
  spacexsi: "xai",
}));

const cache = new Map<string, string>();

function normalizeSvg(raw: string, key: string) {
  let clean = raw
    .replace(/<title>.*?<\/title>/gis, "")
    .replace(/\s(width|height)="[^"]*"/gi, "")
    .replace(/\sstyle="[^"]*"/gi, "");
  // Isolate gradient ids per provider key so multiple icons on one page don't clash
  clean = clean.replace(/\bid="([^"]+)"/g, `id="olx-${key}-$1"`);
  clean = clean.replace(/url\(#([^)]+)\)/g, `url(#olx-${key}-$1)`);
  return clean.replace(/<svg\b/i, '<svg aria-hidden="true" focusable="false"');
}

function resolveKey(hint?: string | null): string | null {
  if (!hint) return null;
  const full = hint.trim().toLowerCase();
  const fullAlias = ALIASES.get(full);
  if (fullAlias && loaderMap.has(fullAlias)) return fullAlias;
  if (loaderMap.has(full)) return full;
  const tokens = full
    .split(/[^a-z0-9]+/g)
    .filter(Boolean);
  for (const token of tokens) {
    const mapped = ALIASES.get(token);
    if (mapped && loaderMap.has(mapped)) return mapped;
    if (loaderMap.has(token)) return token;
  }
  return null;
}

export function ProviderTile({
  provider,
  kind = "model",
  size = "md",
}: {
  provider?: string | null;
  kind?: "model" | "mcp" | "custom";
  size?: "sm" | "md" | "lg";
}) {
  const isCustom = kind === "custom" || provider === "openlynx";
  const key = provider === "openlynx" ? null : resolveKey(provider);
  const [loaded, setLoaded] = useState<{ key: string; svg: string } | null>(null);
  const markup = !key ? "" : (cache.get(key) ?? (loaded?.key === key ? loaded.svg : ""));

  useEffect(() => {
    if (!key || cache.has(key)) return;
    const load = loaderMap.get(key);
    if (!load) return;
    let cancelled = false;
    load()
      .then(raw => {
        if (cancelled) return;
        const normalized = normalizeSvg(raw, key);
        cache.set(key, normalized);
        setLoaded({ key, svg: normalized });
      })
      .catch(() => {
        // Fallback tile icon remains shown if SVG fails to load.
      });
    return () => {
      cancelled = true;
    };
  }, [key]);

  return (
    <span className={"tile " + size + (isCustom ? " custom" : "")} aria-hidden="true">
      {markup ? (
        <span className="tile-svg" dangerouslySetInnerHTML={{ __html: markup }} />
      ) : isCustom ? (
        <Terminal />
      ) : kind === "mcp" ? (
        <Plug />
      ) : (
        <Box />
      )}
    </span>
  );
}
