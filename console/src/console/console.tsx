import { useEffect, useRef, useState, type ReactNode } from "react";
import { useIsFetching, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronRight, Copy as CopyIcon, Database, FileText, Grid2X2, House, KeyRound, LogOut,
  Menu, Moon, PanelLeft, RefreshCw, Search, Settings2, Sun,
} from "lucide-react";
import { Link, NavLink, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { resolveInitialLocale, type Locale } from "../lib/messages";
import { catalogKey, getVersion, refreshCatalog, signOut, type ResourceKind, type Session } from "./api";
import { OpenLynxWordmark } from "./brand-logo";
import { CommandPalette } from "./command-palette";
import { copy, type Copy } from "./copy";
import { Overview } from "./overview";
import { Logs } from "./request-logs";
import { Resources } from "./resources";
import { SessionGate } from "./session";
import { Settings } from "./settings";
import { useTheme, type ThemeMode } from "./theme";
import { ToastProvider } from "./toast";
import { useToast } from "./toast-context";
import "./console.css";

const resourcePages: [string, ResourceKind][] = [
  ["models", "models"],
  ["models/providers", "providers"],
  ["keys", "keys"],
];

function initialLocale(): Locale {
  try { return resolveInitialLocale(localStorage.getItem("openlynx.locale")); }
  catch { return "en-US"; }
}

export function Console() {
  const [locale, setLocale] = useState(initialLocale);
  const theme = useTheme();
  const c = copy[locale];
  useEffect(() => {
    document.documentElement.lang = locale;
    try { localStorage.setItem("openlynx.locale", locale); } catch { /* Private windows can disable storage. */ }
  }, [locale]);
  const language = (
    <div role="group" aria-label={c.locale} className="language">
      {(["en-US", "zh-CN"] as const).map(value => (
        <button key={value} lang={value} aria-pressed={locale === value} onClick={() => setLocale(value)}>
          {value === "en-US" ? "EN" : "中文"}
        </button>
      ))}
    </div>
  );
  return (
    <ToastProvider>
      <SessionGate c={c} language={language}>
        {(session, endSession) => (
          <Workspace
            c={c}
            locale={locale}
            language={language}
            session={session}
            endSession={endSession}
            themeMode={theme.mode}
            resolvedTheme={theme.resolved}
            setThemeMode={theme.setMode}
            toggleTheme={theme.toggle}
          />
        )}
      </SessionGate>
    </ToastProvider>
  );
}

function Workspace({
  c,
  locale,
  language,
  session,
  endSession,
  themeMode,
  resolvedTheme,
  setThemeMode,
  toggleTheme,
}: {
  c: Copy;
  locale: Locale;
  language: ReactNode;
  session: Session;
  endSession: (passwordSet: boolean) => void;
  themeMode: ThemeMode;
  resolvedTheme: "dark" | "light";
  setThemeMode: (mode: ThemeMode) => void;
  toggleTheme: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [railCollapsed, setRailCollapsed] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [logoutState, setLogoutState] = useState<"idle" | "busy" | "failed">("idle");
  const menuButton = useRef<HTMLButtonElement>(null);
  const sidebar = useRef<HTMLElement>(null);
  const gPending = useRef(false);
  const navigate = useNavigate();
  const location = useLocation();
  const client = useQueryClient();
  const notify = useToast();
  const fetching = useIsFetching({ queryKey: ["console"] });
  const version = useQuery({
    queryKey: ["console", "version"],
    queryFn: ({ signal }) => getVersion(signal),
    staleTime: Infinity,
  });
  const catalogRefresh = useMutation({
    mutationFn: refreshCatalog,
    networkMode: "always",
    onSuccess: async catalog => {
      await client.cancelQueries({ queryKey: catalogKey });
      client.setQueryData(catalogKey, catalog);
    },
  });

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const hostLabel = origin.replace(/^https?:\/\//, "");
  const titles: Record<string, string> = {
    "/models": c.models,
    "/models/providers": c.providers,
    "/keys": c.keys,
    "/logs": c.logs,
    "/settings": c.settings,
  };
  const title = titles[location.pathname] ?? c.overview;
  useEffect(() => { document.title = title + " · OpenLynx"; }, [title]);

  async function logout() {
    if (logoutState === "busy") return;
    setLogoutState("busy");
    try {
      await signOut();
      endSession(true);
    } catch {
      setLogoutState("failed");
    }
  }

  useEffect(() => {
    if (!menuOpen) return;
    sidebar.current?.querySelector<HTMLAnchorElement>('nav [aria-current="page"]')?.focus();
    const desktop = window.matchMedia("(min-width: 721px)");
    const closeOnDesktop = () => { if (desktop.matches) setMenuOpen(false); };
    desktop.addEventListener("change", closeOnDesktop);
    const opener = menuButton.current;
    return () => {
      desktop.removeEventListener("change", closeOnDesktop);
      if (!desktop.matches) opener?.focus();
    };
  }, [menuOpen]);

  useEffect(() => {
    function shortcuts(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k" && !document.querySelector("dialog[open]")) {
        event.preventDefault();
        setMenuOpen(false);
        setPaletteOpen(true);
        return;
      }
      if (event.key === "Escape" && menuOpen) {
        setMenuOpen(false);
        return;
      }
      const target = event.target as HTMLElement | null;
      const typing = Boolean(target && /INPUT|TEXTAREA|SELECT/.test(target.tagName)) || Boolean(document.querySelector("dialog[open]"));
      if (typing || event.metaKey || event.ctrlKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === "[") {
        setRailCollapsed(prev => !prev);
        return;
      }
      if (gPending.current) {
        gPending.current = false;
        const map: Record<string, string> = { o: "/", m: "/models", k: "/keys", l: "/logs", s: "/settings" };
        if (map[key]) navigate(map[key]);
      } else if (key === "g") {
        gPending.current = true;
        window.setTimeout(() => { gPending.current = false; }, 900);
      }
    }
    window.addEventListener("keydown", shortcuts);
    return () => window.removeEventListener("keydown", shortcuts);
  }, [menuOpen, navigate]);

  useEffect(() => {
    const state = location.state as { search?: boolean } | null;
    if (location.pathname === "/logs" && state?.search) {
      document.getElementById("log-search")?.focus();
      navigate(location.pathname + location.search, { replace: true });
    }
  }, [location.pathname, location.search, location.state, navigate]);

  const nav = (
    <>
      <div className="brand-row">
        <Link className="brand-link" to="/" aria-label="OpenLynx" onClick={() => setMenuOpen(false)}>
          <OpenLynxWordmark collapsed={railCollapsed && !menuOpen} />
        </Link>
        {version.data && <span className="brand-badge" title={version.data.version}>v{version.data.version}</span>}
      </div>

      <div className="gw-card" title={`${c.gatewayOnline} · ${hostLabel}`}>
        <div className="gw-head">
          <span className="pulse" aria-hidden="true" />
          <span>{c.gatewayOnline}</span>
        </div>
        <div className="gw-addr">
          <span>{hostLabel}</span>
          <button
            className="icon-button sm"
            type="button"
            aria-label={c.copy}
            onClick={() => {
              navigator.clipboard?.writeText(origin + "/v1").then(() => notify(c.copied)).catch(() => {});
            }}
          >
            <CopyIcon />
          </button>
        </div>
        <div className="gw-meta">
          <span><Database />SQLite</span>
          <span>{c.llmGateway}</span>
        </div>
      </div>

      <nav aria-label={c.menu}>
        <div className="nav-label first">{c.workspace}</div>
        <NavLink to="/" end onClick={() => setMenuOpen(false)} title={c.overview}>
          <House /><span className="nav-text">{c.overview}</span>
        </NavLink>
        <div className="nav-label">{c.gatewayGroup}</div>
        <NavLink to="/models" onClick={() => setMenuOpen(false)} title={c.models}>
          <Grid2X2 /><span className="nav-text">{c.models}</span>
        </NavLink>
        <NavLink to="/keys" onClick={() => setMenuOpen(false)} title={c.keys}>
          <KeyRound /><span className="nav-text">{c.keys}</span>
        </NavLink>
        <div className="nav-label">{c.system}</div>
        <NavLink to="/logs" onClick={() => setMenuOpen(false)} title={c.logs}>
          <FileText /><span className="nav-text">{c.logs}</span>
        </NavLink>
        <NavLink to="/settings" onClick={() => setMenuOpen(false)} title={c.settings}>
          <Settings2 /><span className="nav-text">{c.settings}</span>
        </NavLink>
      </nav>

      <div className="rail-foot">
        <div className="rail-controls">
          {language}
          <div className="rail-actions">
            <button
              className="icon-button sm"
              type="button"
              aria-label={c.toggleTheme}
              title={c.toggleTheme}
              onClick={toggleTheme}
            >
              {resolvedTheme === "dark" ? <Sun /> : <Moon />}
            </button>
            {session.authenticated && (
              <button
                className="button sm signout-btn"
                type="button"
                disabled={logoutState === "busy"}
                onClick={() => void logout()}
              >
                <LogOut /><span>{c.signOut}</span>
              </button>
            )}
          </div>
        </div>
        {logoutState === "failed" && <p className="form-error" role="alert">{c.signOutFailed}</p>}
      </div>
    </>
  );

  return (
    <div className={"app" + (menuOpen ? " nav-open" : "") + (railCollapsed ? " rail-collapsed" : "")}>
      {menuOpen && <button className="nav-shade" aria-label={c.close} onClick={() => setMenuOpen(false)} />}
      <aside ref={sidebar} id="sidebar">{nav}</aside>
      <div className="main-shell" inert={menuOpen}>
        <header className="topbar">
          <div className="topbar-left">
            <button
              ref={menuButton}
              className="icon-button mobile-toggle"
              aria-label={c.menu}
              aria-controls="sidebar"
              aria-expanded={menuOpen}
              onClick={() => setMenuOpen(!menuOpen)}
            >
              <Menu />
            </button>
            <button
              className="icon-button desktop-only"
              type="button"
              aria-label={c.toggleSidebar}
              title={`${c.toggleSidebar} ([)`}
              onClick={() => setRailCollapsed(prev => !prev)}
            >
              <PanelLeft />
            </button>
            <div className="breadcrumb">
              <span>{c.workspace}</span><ChevronRight /><strong>{title}</strong>
            </div>
          </div>
          <div className="actions">
            <span className="live-pill"><i aria-hidden="true" />15s</span>
            <button
              className="search-button"
              type="button"
              aria-label={c.commandPalette}
              onClick={() => setPaletteOpen(true)}
            >
              <Search /><span>{c.searchLogs}</span>
              <kbd>{/Mac/.test(navigator.platform) ? "⌘ K" : "Ctrl K"}</kbd>
            </button>
            <button
              className="button primary"
              type="button"
              disabled={fetching > 0}
              onClick={() => void client.invalidateQueries({ queryKey: ["console"] })}
            >
              <RefreshCw className={fetching > 0 ? "spin" : undefined} />{c.refresh}
            </button>
          </div>
        </header>
        <main key={location.pathname}>
          <Routes>
            <Route index element={<Overview c={c} locale={locale} passwordSet={session.password_set} />} />
            {resourcePages.map(([path, kind]) => (
              <Route
                key={path}
                path={path}
                element={<Resources kind={kind} c={c} catalogRefresh={catalogRefresh} />}
              />
            ))}
            <Route path="logs" element={<Logs c={c} locale={locale} />} />
            <Route
              path="settings"
              element={(
                <Settings
                  c={c}
                  passwordSet={session.password_set}
                  onPasswordChanged={endSession}
                  themeMode={themeMode}
                  setThemeMode={setThemeMode}
                />
              )}
            />
          </Routes>
        </main>
      </div>
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        c={c}
        resolvedTheme={resolvedTheme}
        toggleTheme={toggleTheme}
        toggleRail={() => setRailCollapsed(prev => !prev)}
      />
    </div>
  );
}
