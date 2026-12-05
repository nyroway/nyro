import { useEffect, useRef, useState, type ReactNode } from "react";
import { useIsFetching, useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronRight, FileText, Grid2X2, House, KeyRound, LogOut, Menu, Plug, RefreshCw, Search, Server, Settings2 } from "lucide-react";
import { Link, NavLink, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import logo from "../assets/logos/NYRO-logo.png";
import { resolveInitialLocale, type Locale } from "../lib/messages";
import { copy, type Copy } from "./copy";
import { Overview } from "./overview";
import { Logs } from "./request-logs";
import { Resources } from "./resources";
import { catalogKey, refreshCatalog, signOut, type ResourceKind, type Session } from "./api";
import { SessionGate } from "./session";
import { Settings } from "./settings";
import "./console.css";

const resourcePages: [string, ResourceKind][] = [
  ["models", "models"], ["models/providers", "providers"], ["mcps", "mcps"], ["keys", "keys"],
];

function initialLocale(): Locale {
  try { return resolveInitialLocale(localStorage.getItem("openlynx.locale")); }
  catch { return "en-US"; }
}

export function Console() {
  const [locale, setLocale] = useState(initialLocale);
  const c = copy[locale];
  useEffect(() => {
    document.documentElement.lang = locale;
    try { localStorage.setItem("openlynx.locale", locale); } catch { /* Private windows can disable storage. */ }
  }, [locale]);
  const language = <div role="group" aria-label={c.locale} className="language">{(["en-US", "zh-CN"] as const).map(value =>
    <button key={value} lang={value} aria-pressed={locale === value} onClick={() => setLocale(value)}>{value === "en-US" ? "EN" : "中文"}</button>)}</div>;
  return <SessionGate c={c} language={language}>{(session, lock) =>
    <Workspace c={c} locale={locale} language={language} session={session} lock={lock} />}</SessionGate>;
}

function Workspace({ c, locale, language, session, lock }: {
  c: Copy; locale: Locale; language: ReactNode; session: Session; lock: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [logoutState, setLogoutState] = useState<"idle" | "busy" | "failed">("idle");
  const menuButton = useRef<HTMLButtonElement>(null);
  const sidebar = useRef<HTMLElement>(null);
  const navigate = useNavigate();
  const location = useLocation();
  const client = useQueryClient();
  const fetching = useIsFetching({ queryKey: ["console"] });
  const catalogRefresh = useMutation({
    mutationFn: refreshCatalog, networkMode: "always",
    onSuccess: async catalog => {
      await client.cancelQueries({ queryKey: catalogKey });
      client.setQueryData(catalogKey, catalog);
    },
  });
  const titles: Record<string, string> = { "/models": c.models, "/models/providers": c.providers, "/mcps": "MCP",
    "/keys": c.keys, "/logs": c.logs, "/settings": c.settings };
  const title = titles[location.pathname] ?? c.overview;
  useEffect(() => { document.title = title + " · OpenLynx"; }, [title]);

  async function logout() {
    if (logoutState === "busy") return;
    setLogoutState("busy");
    try {
      await signOut();
      lock();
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
        navigate("/logs", { state: { search: true } });
      }
      if (event.key === "Escape") setMenuOpen(false);
    }
    window.addEventListener("keydown", shortcuts);
    return () => window.removeEventListener("keydown", shortcuts);
  }, [navigate]);
  useEffect(() => {
    if (location.state?.search) document.getElementById("log-search")?.focus();
  }, [location]);

  const nav = <><Link className="brand" to="/" onClick={() => setMenuOpen(false)}><img src={logo} alt="" /><strong>OpenLynx</strong></Link>
    <nav aria-label={c.menu}><div className="nav-label">{c.workspace}</div><NavLink to="/" end onClick={() => setMenuOpen(false)}><House />{c.overview}</NavLink>
      <div className="nav-label section">{c.gatewayGroup}</div>
      <NavLink to="/models" onClick={() => setMenuOpen(false)}><Grid2X2 />{c.models}</NavLink>
      <NavLink to="/mcps" onClick={() => setMenuOpen(false)}><Plug />MCP</NavLink>
      <NavLink to="/keys" onClick={() => setMenuOpen(false)}><KeyRound />{c.keys}</NavLink>
      <div className="nav-label section">{c.system}</div><NavLink to="/logs" onClick={() => setMenuOpen(false)}><FileText />{c.logs}</NavLink>
      <NavLink to="/settings" onClick={() => setMenuOpen(false)}><Settings2 />{c.settings}</NavLink></nav>
    <div className="rail-foot"><div className="identity"><span><Server /></span><div><strong>{c.gateway}</strong><small>{c.personal}</small></div></div>
      <div className="rail-controls">{language}{session.authenticated && <button className="button" disabled={logoutState === "busy"}
        onClick={() => void logout()}><LogOut />{c.signOut}</button>}</div>
      {logoutState === "failed" && <p className="form-error" role="alert">{c.signOutFailed}</p>}</div></>;
  return <div className={"app" + (menuOpen ? " nav-open" : "")}>
    {menuOpen && <button className="nav-shade" aria-label={c.close} onClick={() => setMenuOpen(false)} />}
    <aside ref={sidebar} id="sidebar">{nav}</aside><div className="main-shell" inert={menuOpen}><header className="topbar"><div className="breadcrumb">
      <button ref={menuButton} className="icon-button mobile-toggle" aria-label={c.menu} aria-controls="sidebar" aria-expanded={menuOpen} onClick={() => setMenuOpen(!menuOpen)}><Menu /></button>
      <span>{c.workspace}</span><ChevronRight /><strong>{title}</strong></div>
      <div className="actions"><button className="search-button" aria-label={c.searchLogs} onClick={() => navigate("/logs", { state: { search: true } })}>
        <Search /><span>{c.searchLogs}</span><kbd>{/Mac/.test(navigator.platform) ? "⌘ K" : "Ctrl K"}</kbd></button>
        <button className="button primary" disabled={fetching > 0} onClick={() => void client.invalidateQueries({ queryKey: ["console"] })}>
          <RefreshCw />{c.refresh}</button></div></header>
      <main key={location.pathname}><Routes><Route index element={<Overview c={c} locale={locale} />} />
        {resourcePages.map(([path, kind]) => <Route key={path} path={path}
          element={<Resources kind={kind} c={c} catalogRefresh={catalogRefresh} />} />)}
        <Route path="logs" element={<Logs c={c} locale={locale} />} />
        <Route path="settings" element={<Settings c={c} passwordSet={session.password_set} onPasswordSaved={lock} />} /></Routes></main>
      <footer><span><Server />SQLite</span><span>{c.access}</span></footer></div>
  </div>;
}
