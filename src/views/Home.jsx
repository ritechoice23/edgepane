import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.js";
import { BrandIcon, UiIcon } from "../components/Icons.jsx";
import SysButtons from "../components/SysButtons.jsx";
import { useToast } from "../components/Toast.jsx";
import { forgetMeta, getMeta, osBrand, saveMeta, seedMeta } from "../lib/servermeta.js";
import { Bell, fmtUptime } from "../os/TopBar.jsx";
import { useAlerts } from "../notifications.js";
import { formatCombo, useBindings } from "../shortcuts.js";
import { useThemePref } from "../theme.js";
import edgePaneIcon from "../assets/edgepane.svg";
import Login from "./Login.jsx";

const tone = (pct, warn = 75, bad = 90) => (pct >= bad ? "bad" : pct >= warn ? "warn" : "ok");

function Meter({ label, value, text, pct }) {
  return (
    <div className="vital">
      <div className="vital-top">
        <span>{label}</span>
        <b>{value}</b>
      </div>
      <div className="vital-bar">
        <i className={tone(pct)} style={{ width: `${Math.max(2, Math.min(100, pct || 0))}%` }} />
      </div>
      {text && <small>{text}</small>}
    </div>
  );
}

const timeAgo = (ms) => {
  const m = Math.round((Date.now() - ms) / 60000);
  if (m < 2) return "just now";
  if (m < 60) return `${m} min ago`;
  if (m < 1440) return `${Math.round(m / 60)} h ago`;
  return `${Math.round(m / 1440)} d ago`;
};

/** A server that is open right now: what it is, how it is doing, and a way back in. */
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
  const status = down ? ["bad", "Not responding"] : alerts.length ? [crit ? "bad" : "warn", `${alerts.length} ${alerts.length === 1 ? "alert" : "alerts"}`] : ["ok", "Healthy"];
  const cpus = Number(info?.cpus) || 1;
  const load = parseFloat(info?.load) || 0;
  const mem = Number(info?.memPct);
  const disk = Number(info?.diskPct);
  const os = info?.os || getMeta(s.profileId)?.os;

  return (
    <article className={`srv-big ${status[0]}`}>
      <header>
        <BrandIcon id={osBrand(os)} size={52} />
        <div className="srv-big-id">
          <h2>{s.label}</h2>
          <p>{os || "Detecting system…"}</p>
        </div>
        <span className={`pill ${status[0]}`}>
          <i className={`dot ${status[0]}`} /> {status[1]}
        </span>
      </header>
      <dl className="srv-facts">
        <div>
          <dt>Address</dt>
          <dd>{info?.ip || s.host}</dd>
        </div>
        <div>
          <dt>Signed in as</dt>
          <dd>{s.user}</dd>
        </div>
        <div>
          <dt>Kernel</dt>
          <dd>{info?.kernel || "–"}</dd>
        </div>
        <div>
          <dt>Uptime</dt>
          <dd>{info ? fmtUptime(info.upsecs) : "–"}</dd>
        </div>
      </dl>
      <div className="srv-meters">
        <Meter label="CPU load" value={info ? load.toFixed(2) : "–"} pct={(load / cpus) * 100} text={info ? `${cpus} ${cpus === 1 ? "core" : "cores"}` : ""} />
        <Meter label="Memory" value={info ? `${mem}%` : "–"} pct={mem} text={info?.mem} />
        <Meter label="Disk" value={info ? `${disk}%` : "–"} pct={disk} text={info?.disk} />
      </div>
      {alerts.length > 0 && (
        <div className="srv-alerts">
          {alerts.slice(0, 2).map((a) => (
            <div key={a.id} className={a.severity === "crit" ? "crit" : ""}>
              {a.message}
            </div>
          ))}
          {alerts.length > 2 && <div className="more">+{alerts.length - 2} more</div>}
        </div>
      )}
      <footer>
        <button className="btn primary" onClick={() => onEnter(s.id)}>
          Open desktop <UiIcon name="arrow" size={14} />
        </button>
        <button className="btn ghost" onClick={() => onClose(s.id)}>
          Disconnect
        </button>
      </footer>
    </article>
  );
}

function SavedCard({ p, onConnect, onForget }) {
  const meta = getMeta(p.id);
  return (
    <article className="srv-saved" onDoubleClick={() => onConnect(p)}>
      <BrandIcon id={osBrand(meta?.os)} size={44} />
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
