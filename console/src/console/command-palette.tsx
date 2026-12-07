import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Building2, Copy as CopyIcon, FileText, Grid2X2, House, KeyRound, Moon, PanelLeft, Plug, Search, Settings2, Sun,
} from "lucide-react";
import { useNavigate } from "react-router-dom";
import type { Copy } from "./copy";
import { useToast } from "./toast-context";

interface CommandItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: ReactNode;
  run: () => void;
}

interface PaletteProps {
  onClose: () => void;
  c: Copy;
  resolvedTheme: "dark" | "light";
  toggleTheme: () => void;
  toggleRail: () => void;
}

export function CommandPalette({
  open,
  ...props
}: PaletteProps & { open: boolean }) {
  if (!open) return null;
  return <CommandPaletteDialog {...props} />;
}

function CommandPaletteDialog({
  onClose,
  c,
  resolvedTheme,
  toggleTheme,
  toggleRail,
}: PaletteProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const navigate = useNavigate();
  const notify = useToast();

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

  const commands = useMemo<CommandItem[]>(() => [
    { id: "go-overview", group: c.navigate, label: c.overview, hint: "G O", icon: <House />, run: () => navigate("/") },
    { id: "go-models", group: c.navigate, label: c.models, hint: "G M", icon: <Grid2X2 />, run: () => navigate("/models") },
    { id: "go-providers", group: c.navigate, label: c.providers, icon: <Building2 />, run: () => navigate("/models/providers") },
    { id: "go-mcp", group: c.navigate, label: c.mcpServers, hint: "G P", icon: <Plug />, run: () => navigate("/mcps") },
    { id: "go-keys", group: c.navigate, label: c.keys, hint: "G K", icon: <KeyRound />, run: () => navigate("/keys") },
    { id: "go-logs", group: c.navigate, label: c.logs, hint: "G L", icon: <FileText />, run: () => navigate("/logs") },
    { id: "go-settings", group: c.navigate, label: c.settings, hint: "G S", icon: <Settings2 />, run: () => navigate("/settings") },
    {
      id: "act-search-logs", group: c.quickActions, label: c.searchLogs, icon: <Search />,
      run: () => navigate("/logs", { state: { search: true } }),
    },
    {
      id: "act-copy-v1", group: c.quickActions, label: c.copy, hint: "/v1", icon: <CopyIcon />,
      run: () => {
        navigator.clipboard?.writeText(origin + "/v1").then(() => notify(c.copied)).catch(() => {});
      },
    },
    {
      id: "act-theme", group: c.quickActions, label: c.toggleTheme,
      icon: resolvedTheme === "dark" ? <Sun /> : <Moon />,
      run: toggleTheme,
    },
    {
      id: "act-rail", group: c.quickActions, label: c.toggleSidebar, hint: "[",
      icon: <PanelLeft />, run: toggleRail,
    },
  ], [c, navigate, notify, origin, resolvedTheme, toggleRail, toggleTheme]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter(item =>
      item.label.toLowerCase().includes(q) || item.group.toLowerCase().includes(q) || item.hint?.toLowerCase().includes(q),
    );
  }, [commands, query]);

  const clampedActive = Math.min(active, Math.max(0, filtered.length - 1));

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    dialog.showModal();
    inputRef.current?.focus();
    return () => {
      if (dialog.open) dialog.close();
    };
  }, []);

  function runAt(index: number) {
    const item = filtered[index];
    if (!item) return;
    onClose();
    item.run();
  }

  let lastGroup = "";

  return (
    <dialog
      ref={ref}
      className="palette-dialog"
      aria-label={c.commandPalette}
      onCancel={event => { event.preventDefault(); onClose(); }}
      onClick={event => { if (event.target === event.currentTarget) onClose(); }}
    >
      <div className="palette">
        <div className="palette-in">
          <Search aria-hidden="true" />
          <input
            ref={inputRef}
            value={query}
            placeholder={c.commandPlaceholder}
            aria-label={c.commandPlaceholder}
            onChange={e => { setQuery(e.target.value); setActive(0); }}
            onKeyDown={e => {
              if (e.key === "ArrowDown" && filtered.length) {
                e.preventDefault();
                setActive(i => (i + 1) % filtered.length);
              } else if (e.key === "ArrowUp" && filtered.length) {
                e.preventDefault();
                setActive(i => (i - 1 + filtered.length) % filtered.length);
              } else if (e.key === "Enter" && filtered.length) {
                e.preventDefault();
                runAt(clampedActive);
              }
            }}
          />
          <kbd>esc</kbd>
        </div>
        <div className="palette-list" role="listbox">
          {filtered.length ? filtered.map((item, i) => {
            const showLabel = item.group !== lastGroup;
            lastGroup = item.group;
            return (
              <div key={item.id}>
                {showLabel && <div className="palette-group">{item.group}</div>}
                <button
                  type="button"
                  role="option"
                  aria-selected={i === clampedActive}
                  className={"palette-item" + (i === clampedActive ? " on" : "")}
                  onMouseEnter={() => setActive(i)}
                  onClick={() => runAt(i)}
                >
                  {item.icon}
                  <span>{item.label}</span>
                  {item.hint && <kbd>{item.hint}</kbd>}
                </button>
              </div>
            );
          }) : <div className="palette-empty">{c.noResults}</div>}
        </div>
      </div>
    </dialog>
  );
}
