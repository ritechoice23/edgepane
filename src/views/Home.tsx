import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import SysButtons from "../components/SysButtons.tsx";
import { useToast } from "../components/Toast.tsx";
import { forgetMeta, getMeta, osBrand, saveMeta, seedMeta } from "../lib/servermeta.ts";
import { Bell, fmtUptime } from "../os/TopBar.tsx";
import { useAlerts } from "../notifications.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useThemePref } from "../theme.ts";
import edgePaneIcon from "../assets/edgepane.svg";
import Login from "./Login.tsx";

const tone = (pct, warn = 75, bad = 90) => (pct >= bad ? "bad" : pct >= warn ? "warn" : "ok");

const timeAgo = (ms) => {
  const m = Math.round((Date.now() - ms) / 60000);
  if (m < 2) return "just now";
  if (m < 60) return `${m} min ago`;
  if (m < 1440) return `${Math.round(m / 60)} h ago`;
  return `${Math.round(m / 1440)} d ago`;
};

/** A server that is open right now: what it is, four numbers, and a way back in. */
function OpenCard({ s, onEnter, onClose }) {
  const alerts = useAlerts(s.id);
  const [info, setInfo] = useState(null);
  useEffect(() => {
    let stop = false;
    const tick = () =>
      api
        .systemInfo(s.id)
        .then((i) => {
          if (stop) return;
          setInfo(i);
          saveMeta(s.profileId, i);
        })
        .catch(() => !stop && setInfo(false));
    tick();
    const t = setInterval(tick, 15000);
    return () => {
      stop = true;
      clearInterval(t);
    };
  }, [s.id, s.profileId]);

  const crit = alerts.some((a) => a.severity === "crit");
  const down = info === false || alerts.some((a) => a.kind === "offline");
  const state = down ? "bad" : alerts.length ? (crit ? "bad" : "warn") : "ok";
  const note = down ? "Not responding" : alerts.length ? `${alerts.length} ${alerts.length === 1 ? "alert" : "alerts"}` : "";
  const cpus = Number(info?.cpus) || 1;
  const load = parseFloat(info?.load) || 0;
  const mem = Number(info?.memPct);
  const disk = Number(info?.diskPct);
  const os = info?.os || getMeta(s.profileId)?.os;
  const stat = (label, value, t, title) => (
    <div title={title}>
      <dt>{label}</dt>
      <dd className={t}>{value}</dd>
    </div>
  );

  return (
    <article className={`srv-big ${state === "ok" ? "" : state}`}>
      <header>
        <BrandIcon id={osBrand(os)} size={36} />
        <div className="srv-big-id">
          <h2>
            <i className={`dot ${state}`} />
            {s.label}
          </h2>
          <p>
            {s.user}@{info?.ip || s.host}
            {os ? ` · ${os}` : ""}
          </p>
        </div>
        <button className="btn primary sm" onClick={() => onEnter(s.id)}>
          Open
        </button>
        <button className="icon-btn" title="Disconnect" aria-label={`Disconnect ${s.label}`} onClick={() => onClose(s.id)}>
          <UiIcon name="close" size={13} />
        </button>
      </header>
      <dl className="srv-facts">
        {stat("CPU", info ? load.toFixed(2) : "–", info ? tone((load / cpus) * 100) : "", info ? `Load average on ${cpus} ${cpus === 1 ? "core" : "cores"}` : "")}
        {stat("Memory", info ? `${mem}%` : "–", info ? tone(mem) : "", info?.mem)}
        {stat("Disk", info ? `${disk}%` : "–", info ? tone(disk) : "", info?.disk)}
        {stat("Uptime", info ? fmtUptime(info.upsecs) : "–", "", info?.kernel)}
      </dl>
      {(note || alerts.length > 0) && (
        <div className={`srv-alert ${state}`}>
          {alerts[0]?.message || note}
          {alerts.length > 1 && <em> +{alerts.length - 1} more</em>}
        </div>
      )}
    </article>
  );
}

function SavedCard({ p, onConnect, onForget }) {
  const meta = getMeta(p.id);
  return (
    <article className="srv-saved" onDoubleClick={() => onConnect(p)}>
      <BrandIcon id={osBrand(meta?.os)} size={36} />
      <div className="srv-saved-id">
        <h3>{p.name}</h3>
        <p>{meta?.os || "Not connected yet"}</p>
        <small>
          {p.user}@{meta?.ip || p.host}
          {p.port !== 22 ? `:${p.port}` : ""}
          {meta?.seen ? ` · last seen ${timeAgo(meta.seen)}` : ""}
        </small>
      </div>
      <div className="srv-saved-act">
        <button className="btn primary" onClick={() => onConnect(p)}>
          Sign in
        </button>
        <button className="icon-btn" title="Forget this server" aria-label={`Forget ${p.name}`} onClick={() => onForget(p)}>
          <UiIcon name="trash" size={14} />
        </button>
      </div>
    </article>
  );
}

function greeting() {
  const h = new Date().getHours();
  return h < 5 ? "Working late" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening";
}

/** The first page: your servers. Everything about the app itself lives in Settings. */
export default function Home({ sessions, connecting, onEnter, onCloseServer, onConnectProfile, onNewServer, onCancelConnect, onConnected, onAction, onSettings }) {
  const toast = useToast();
  const keys = useBindings();
  const [, setPref, resolved] = useThemePref();
  const [profiles, setProfiles] = useState(null);

  const refresh = useCallback(
    () =>
      api
        .profilesList()
        .then((l) => (seedMeta(l), setProfiles(l)))
        .catch(() => setProfiles([])),
    []
  );
  useEffect(() => {
    refresh();
  }, [refresh, connecting]);
  // Opening a different data folder brings in that folder's servers.
  useEffect(() => {
    window.addEventListener("edgepane:data-changed", refresh);
    return () => window.removeEventListener("edgepane:data-changed", refresh);
  }, [refresh]);

  const forget = async (p) => {
    try {
      await api.profileDelete(p.id);
      forgetMeta(p.id);
      toast(`Forgot ${p.name}`);
      refresh();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const openIds = new Set(sessions.map((s) => s.profileId));
  const saved = (profiles || []).filter((p) => !openIds.has(p.id));
  const empty = profiles && sessions.length === 0 && saved.length === 0;

  return (
    <div className="home">
      <div className="home-bar" data-tauri-drag-region>
        <div className="home-brand" data-tauri-drag-region>
          <img src={edgePaneIcon} alt="" width="20" height="20" />
          EdgePane
        </div>
        <div className="home-bar-r">
          <Bell onAction={onAction} />
          <button className="menu-btn" title={`Settings (${formatCombo(keys.settings)})`} aria-label="Settings" onClick={() => onSettings()}>
            <UiIcon name="config" size={15} />
          </button>
          <button className="menu-btn" title="Switch light / dark" aria-label="Switch light or dark" onClick={() => setPref(resolved === "dark" ? "light" : "dark")}>
            <UiIcon name={resolved === "dark" ? "sun" : "moon"} size={15} />
          </button>
          <SysButtons />
        </div>
      </div>

      {connecting ? (
        <Login key={connecting.profile?.id || "new"} initial={connecting.profile} initialError={connecting.error} initialTrust={connecting.trust} onConnected={onConnected} onBack={onCancelConnect} />
      ) : (
        <main className="home-main">
          <div className="home-wrap">
            {empty ? (
              <div className="home-hero">
                <img src={edgePaneIcon} alt="" width="72" height="72" />
                <h1>Use any Linux server like a desktop</h1>
                <p>Files, terminal, services, firewall and more, over a plain SSH connection. Nothing to install on the server.</p>
                <button className="btn primary big" onClick={onNewServer}>
                  <UiIcon name="plus" size={15} /> Add your first server
                </button>
              </div>
            ) : (
              <>
                <header className="home-head">
                  <div>
                    <h1>{greeting()}</h1>
                    <p>{sessions.length ? `${sessions.length} open · ` : ""}{(profiles || []).length} {(profiles || []).length === 1 ? "server" : "servers"} saved</p>
                  </div>
                  <button className="btn primary" onClick={onNewServer} title={formatCombo(keys.newServer)}>
                    <UiIcon name="plus" size={14} /> Add server
                  </button>
                </header>

                {sessions.length > 0 && (
                  <section className="home-sec">
                    <h2>Open now</h2>
                    <div className="srv-big-grid">
                      {sessions.map((s) => (
                        <OpenCard key={s.id} s={s} onEnter={onEnter} onClose={onCloseServer} />
                      ))}
                    </div>
                  </section>
                )}

                {saved.length > 0 && (
                  <section className="home-sec">
                    <h2>{sessions.length ? "Other servers" : "Your servers"}</h2>
                    <div className="srv-saved-grid">
                      {saved.map((p) => (
                        <SavedCard key={p.id} p={p} onConnect={onConnectProfile} onForget={forget} />
                      ))}
                    </div>
                  </section>
                )}
              </>
            )}
          </div>
        </main>
      )}
    </div>
  );
}
