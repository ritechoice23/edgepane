import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.js";
import { UiIcon } from "../components/Icons.jsx";
import Notifications from "../components/Notifications.jsx";
import SysButtons from "../components/SysButtons.jsx";
import { useToast } from "../components/Toast.jsx";
import ErrorBoundary from "../components/ErrorBoundary.jsx";
import { fmtUptime } from "../os/TopBar.jsx";
import { useAlerts, useNotifications } from "../notifications.js";
import { formatCombo, useBindings } from "../shortcuts.js";
import { useThemePref } from "../theme.js";
import edgeDesktopIcon from "../assets/edge-desktop.svg";
import Connect from "./Connect.jsx";

const Agents = lazy(() => import("./Agents.jsx"));
const Preferences = lazy(() => import("./Preferences.jsx"));
const Shortcuts = lazy(() => import("./Shortcuts.jsx"));

export const PAGES = [
  ["servers", "Servers", "monitor", "Connect to a server, or go back into one that is already open."],
  ["notifications", "Notifications", "bell", "Everything that needs your attention, across all servers."],
  ["agents", "AI agents", "agent", "Let tools such as Claude Code, Codex and OpenCode work with your servers."],
  ["preferences", "Preferences", "config", "Where your data is kept, background monitoring and alert limits."],
  ["shortcuts", "Keyboard shortcuts", "keyboard", "See and change every shortcut."],
];

/** A server that is open right now: live status and a way back in. */
function OpenCard({ s, onEnter, onClose }) {
  const alerts = useAlerts(s.id);
  const [info, setInfo] = useState(null);
  useEffect(() => {
    let stop = false;
    const tick = () => api.systemInfo(s.id).then((i) => !stop && setInfo(i)).catch(() => !stop && setInfo(false));
    tick();
    const t = setInterval(tick, 15000);
    return () => {
      stop = true;
      clearInterval(t);
    };
  }, [s.id]);

  const crit = alerts.some((a) => a.severity === "crit");
  const status = info === false || alerts.some((a) => a.kind === "offline") ? ["bad", "Not responding"] : alerts.length ? [crit ? "bad" : "warn", `${alerts.length} ${alerts.length === 1 ? "alert" : "alerts"}`] : ["ok", "Connected"];

  return (
    <div className="srv-card open" onDoubleClick={() => onEnter(s.id)}>
      <div className="srv-card-top">
        <i className={`dot ${status[0]}`} />
        <div className="srv-card-name">
          <b>{s.label}</b>
          <small>
            {s.user}@{s.host}
            {s.port !== 22 ? `:${s.port}` : ""}
          </small>
        </div>
        <span className={`pill ${status[0]}`}>{status[1]}</span>
      </div>
      <div className="srv-card-stats">
        <span>
          MEM <b className={Number(info?.memPct) > 85 ? "hot" : ""}>{info ? `${info.memPct}%` : "–"}</b>
        </span>
        <span>
          LOAD <b>{info?.load?.split(" ")[0] || "–"}</b>
        </span>
        <span>
          UP <b>{info ? fmtUptime(info.upsecs) : "–"}</b>
        </span>
      </div>
      {alerts.slice(0, 2).map((a) => (
        <div key={a.id} className={`srv-card-alert ${a.severity}`}>
          {a.message}
        </div>
      ))}
      <div className="srv-card-act">
        <button className="btn primary" onClick={() => onEnter(s.id)}>
          Enter
        </button>
        <button className="btn" onClick={() => onClose(s.id)}>
          Disconnect
        </button>
      </div>
    </div>
  );
}

function SavedCard({ p, onConnect, onRemove }) {
  return (
    <div className="srv-card" onDoubleClick={() => onConnect(p)}>
      <div className="srv-card-top">
        <i className="dot off" />
        <div className="srv-card-name">
          <b>{p.name}</b>
          <small>
            {p.user}@{p.host}
            {p.port !== 22 ? `:${p.port}` : ""}
          </small>
        </div>
        <span className="pill">Not connected</span>
      </div>
      <div className="srv-card-act">
        <button className="btn primary" onClick={() => onConnect(p)}>
          Connect
        </button>
        <button className="btn ghost" onClick={() => onRemove(p)}>
          Forget
        </button>
      </div>
    </div>
  );
}

function Servers({ sessions, profiles, onEnter, onClose, onConnect, onNew, onRemove }) {
  const keys = useBindings();
  const openIds = new Set(sessions.map((s) => s.profileId));
  const saved = profiles.filter((p) => !openIds.has(p.id));
  return (
    <div className="obs-scroll">
      <div className="home-actions">
        <button className="btn primary" onClick={onNew}>
          <UiIcon name="plus" size={13} /> Add server
        </button>
        <span className="muted small">{formatCombo(keys.newServer)}</span>
      </div>
      {sessions.length > 0 && (
        <section className="home-sec">
          <h3>Open now</h3>
          <div className="srv-grid">
            {sessions.map((s) => (
              <OpenCard key={s.id} s={s} onEnter={onEnter} onClose={onClose} />
            ))}
          </div>
        </section>
      )}
      {saved.length > 0 && (
        <section className="home-sec">
          <h3>Saved servers</h3>
          <div className="srv-grid">
            {saved.map((p) => (
              <SavedCard key={p.id} p={p} onConnect={onConnect} onRemove={onRemove} />
            ))}
          </div>
        </section>
      )}
      {sessions.length === 0 && saved.length === 0 && (
        <div className="home-empty">
          <img src={edgeDesktopIcon} alt="" width="56" height="56" />
          <h2>Use any Linux server like a desktop</h2>
          <p className="muted">Add your first server to get started. Passwords are never saved.</p>
          <button className="btn primary" onClick={onNew}>
            <UiIcon name="plus" size={13} /> Add server
          </button>
        </div>
      )}
    </div>
  );
}

/** The page you land on before entering a server, and the place for everything that is not about one server. */
export default function Home({ sessions, page, setPage, connecting, onEnter, onCloseServer, onConnectProfile, onNewServer, onCancelConnect, onConnected, onAction }) {
  const toast = useToast();
  const [, setPref, resolved] = useThemePref();
  const { count, crit } = useNotifications();
  const [profiles, setProfiles] = useState([]);

  const refresh = useCallback(() => api.profilesList().then(setProfiles).catch(() => {}), []);
  useEffect(() => {
    refresh();
  }, [refresh, connecting]);

  const forget = async (p) => {
    try {
      await api.profileDelete(p.id);
      toast(`Forgot ${p.name}`);
      refresh();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const cur = PAGES.find((p) => p[0] === page) || PAGES[0];

  return (
    <div className="home">
      <div className="home-bar" data-tauri-drag-region>
        <div className="home-brand" data-tauri-drag-region>
          <img src={edgeDesktopIcon} alt="" width="20" height="20" />
          Edge Desktop
        </div>
        <div className="home-bar-r">
          <button className="menu-btn" title="Switch light / dark" onClick={() => setPref(resolved === "dark" ? "light" : "dark")}>
            {resolved === "dark" ? "☀" : "☾"}
          </button>
          <SysButtons />
        </div>
      </div>
      <div className="home-body">
        <nav className="home-nav" aria-label="Home">
          {PAGES.map(([id, label, icon]) => (
            <button key={id} className={`home-nav-item ${page === id ? "on" : ""}`} onClick={() => setPage(id)}>
              <UiIcon name={icon} size={16} />
              <span>{label}</span>
              {id === "servers" && sessions.length > 0 && <em className="nav-count">{sessions.length}</em>}
              {id === "notifications" && count > 0 && <em className={`nav-count ${crit ? "bad" : "warn"}`}>{count}</em>}
            </button>
          ))}
        </nav>
        <main className="home-main">
          <header className="home-head">
            <h1>{cur[1]}</h1>
            <p>{cur[3]}</p>
          </header>
          <div className="home-page">
            <ErrorBoundary key={cur[0]}>
              <Suspense fallback={<div className="center muted">Loading…</div>}>
                {cur[0] === "servers" && (
                  <Servers sessions={sessions} profiles={profiles} onEnter={onEnter} onClose={onCloseServer} onConnect={onConnectProfile} onNew={onNewServer} onRemove={forget} />
                )}
                {cur[0] === "notifications" && (
                  <div className="obs-scroll">
                    <Notifications onAction={onAction} />
                  </div>
                )}
                {cur[0] === "agents" && <Agents active />}
                {cur[0] === "preferences" && <Preferences />}
                {cur[0] === "shortcuts" && <Shortcuts />}
              </Suspense>
            </ErrorBoundary>
          </div>
        </main>
      </div>
      {connecting && <Connect key={connecting.profile?.id || "new"} initial={connecting.profile} initialError={connecting.error} onConnected={onConnected} onClose={onCancelConnect} />}
    </div>
  );
}
