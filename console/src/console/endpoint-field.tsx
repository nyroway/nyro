import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import type { Copy } from "./copy";
import { endpointSuggestions, geminiModelPlaceholder, maskedEndpoint } from "./provider-endpoints";

export function EndpointField({ value, onChange, c, protocol, singleModel, keptQuery = false }: {
  value: string;
  onChange: (value: string) => void;
  c: Copy;
  protocol?: string;
  singleModel: boolean;
  keptQuery?: boolean;
}) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const selection = useRef<[number, number] | null>(null);
  const [menu, setMenu] = useState<"closed" | "typing" | "browse">("closed");
  const [active, setActive] = useState(-1);
  const raw = value.trim();
  const options = endpointSuggestions(raw, menu === "browse");
  const open = menu === "browse" || (menu === "typing" && options.length > 0);
  useEffect(() => {
    if (open && active >= 0) list.current?.children[active]?.scrollIntoView({ block: "nearest" });
  }, [open, active]);

  useLayoutEffect(() => {
    if (selection.current) {
      input.current?.setSelectionRange(...selection.current);
      selection.current = null;
    }
  }, [value, menu]);

  function choose(url: string) {
    const model = singleModel && geminiModelPlaceholder(url);
    if (url.startsWith("/")) selection.current = [0, 0];
    else if (model) selection.current = [model.index, model.index + model[0].length];
    onChange(url);
    input.current?.focus();
    setMenu("closed");
    setActive(-1);
  }

  const hint = raw.startsWith("/") ? c.endpointOriginHint
    : singleModel && geminiModelPlaceholder(raw) ? c.endpointModelHint : c.providerEndpointHint;

  return (
    <div>
      <div className="endpoint-input">
        <label htmlFor={id}>{c.upstreamEndpoint}</label>
        <div className="endpoint-control">
          <input ref={input} id={id} type="url" required value={value} spellCheck={false} placeholder="https://api.example.com"
            aria-describedby={id + "-hint"} role="combobox" aria-autocomplete="list" aria-expanded={open}
            aria-controls={open ? id + "-list" : undefined} aria-activedescendant={open && active >= 0 ? id + "-" + active : undefined}
            onFocus={() => setMenu("typing")} onBlur={() => { setMenu("closed"); setActive(-1); }}
            onClick={() => { if (!open) setMenu("typing"); }}
            onChange={event => { onChange(event.target.value); setMenu("typing"); setActive(-1); }}
            onKeyDown={event => {
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                const count = open ? options.length : endpointSuggestions(raw, true).length;
                if (!open) setMenu("browse");
                if (count) setActive(event.key === "ArrowDown" ? (active + 1) % count : (active <= 0 ? count - 1 : active - 1));
              } else if (open && event.key === "Enter" && active >= 0) {
                event.preventDefault();
                choose(options[active].url);
              } else if (open && event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                setMenu("closed");
                setActive(-1);
              }
            }} />
          <button type="button" className="endpoint-toggle" aria-label={c.chooseProtocolPath}
            title={c.chooseProtocolPath} aria-haspopup="listbox" aria-expanded={open} aria-controls={open ? id + "-list" : undefined}
            onMouseDown={event => event.preventDefault()}
            onClick={() => { input.current?.focus(); setMenu(open ? "closed" : "browse"); setActive(-1); }}>
            <ChevronDown aria-hidden="true" size={16} />
          </button>
        </div>
        {open && (
          <ul ref={list} id={id + "-list"} className="endpoint-options" role="listbox" aria-label={c.suggestedPaths}>
            {options.map((option, i) => (
              <li key={option.name} id={id + "-" + i} role="option" aria-selected={i === active}
                aria-label={option.name} aria-describedby={id + "-url-" + i}
                onMouseDown={event => event.preventDefault()} onClick={() => choose(option.url)}>
                <span>{option.name}</span><code id={id + "-url-" + i}>{option.path}</code>
              </li>
            ))}
            {!options.length && <li role="option" aria-disabled="true">{c.noEndpointPaths}</li>}
          </ul>
        )}
      </div>
      {protocol ? (
        <span className="detect-pill" id={id + "-hint"}><i />{c.detectedProtocol}: <strong>{protocol}</strong></span>
      ) : <small id={id + "-hint"}>{hint}</small>}
      {protocol && (
        <output aria-label={c.effectiveEndpoint} className="endpoint-preview">{maskedEndpoint(raw, keptQuery)}</output>
      )}
    </div>
  );
}
