import { useEffect, useRef, useState } from "react";
import { api as backend, errText } from "../api.js";
import { useThemePref } from "../theme.js";
import { formatCombo, useBindings } from "../shortcuts.js";
import { useToast } from "../components/Toast.jsx";
import Modal from "../components/Modal.jsx";
import { getCurrentWindow } from "@tauri-apps/api/window";

const inTauri = () => typeof window !== "undefined" && !!window.__TAURI_INTERNALS__?.metadata;

/** Minimize / maximize / close for the frameless app window (drag the bar to move it). */
function SysButtons() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    if (!inTauri()) return;
    const w = getCurrentWindow();
    const sync = () => w.isMaximized().then(setMax).catch(() => {});
    sync();
    let off;
    w.onResized(sync).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, []);
  if (!inTauri()) return null;
  const w = getCurrentWindow();
  return (
    <div className="sys-btns">
      <button className="sys-btn" title="Minimize" aria-label="Minimize" onClick={() => w.minimize()}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 5h10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
      <button className="sys-btn" title={max ? "Restore" : "Maximize"} aria-label="Maximize" onClick={() => w.toggleMaximize()}>
        {max ? (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M2.5 2.5V.5h7v7h-2M.5 2.5h7v7h-7z" stroke="currentColor" strokeWidth="1" /></svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x=".5" y=".5" width="9" height="9" stroke="currentColor" strokeWidth="1" /></svg>
        )}
      </button>
      <button className="sys-btn close" title="Close" aria-label="Close" onClick={() => w.close()}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
    </div>
  );
}

const SunIcon = () => (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round">
    <circle cx="8" cy="8" r="3" />
    <path d="M8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M3.4 12.6l1.1-1.1M11.5 4.5l1.1-1.1" />
  </svg>
);
const MoonIcon = () => (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round">
    <path d="M13.5 9.6A5.7 5.7 0 0 1 6.4 2.5a5.7 5.7 0 1 0 7.1 7.1Z" />
  </svg>
);
const PowerIcon = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <path d="M8 1.8v6M4.6 4a5.2 5.2 0 1 0 6.8 0" />
  </svg>
);

const LockIcon = ({ open }) => (
  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <rect x="3" y="7" width="10" height="7" rx="1.8" />
    <path d={open ? "M5.5 7V5a2.5 2.5 0 0 1 4.9-.7" : "M5.5 7V5a2.5 2.5 0 0 1 5 0v2"} />
  </svg>
);
const Chevron = () => (
  <svg width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 3.5 5 6.5 8 3.5" />
  </svg>
);
const PlusIcon = () => (
  <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M6 2v8M2 6h8" />
  </svg>
);

/** Centered server pill + dropdown: switch between open servers, reopen saved ones, add another. */
function ServerSwitcher({ session, servers, activeId, active, onSwitch, onAdd, onClose }) {
  const keys = useBindings();
  const [open, setOpen] = useState(false);
  const [saved, setSaved] = useState([]);
  const ref = useRef(null);

  useEffect(() => {
    if (!open) return;
    backend.profilesList().then(setSaved).catch(() => {});
    const off = (e) => !ref.current?.contains(e.target) && setOpen(false);
    const esc = (e) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", off);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", off);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  useEffect(() => {
    if (!active) return;
    const on = (e) => e.detail === "serverMenu" && setOpen((o) => !o);
    window.addEventListener("edge:action", on);
    return () => window.removeEventListener("edge:action", on);
  }, [active]);

  const openIds = new Set(servers.map((x) => x.profileId));
  const others = saved.filter((p) => !openIds.has(p.id));
  const pick = (fn) => () => {
    setOpen(false);
    fn();
  };

  return (
    <div className="tb-center" ref={ref}>
      <button className={`server-pill ${open ? "open" : ""}`} onClick={() => setOpen(!open)} title={`Switch server (${formatCombo(keys.serverMenu)})`}>
        <i className="dot" />
        <span className="srv-name">{session.label}</span>
        {servers.length > 1 && <span className="srv-count">{servers.length}</span>}
        <Chevron />
      </button>
      {open && (
        <div className="menu-pop srv-pop">
          <div className="srv-head">Open servers</div>
          {servers.map((x, i) => (
            <div key={x.id} className={`srv-row ${x.id === activeId ? "cur" : ""}`}>
              <button className="srv-main" onClick={pick(() => onSwitch(x.id))}>
                <i className="dot" />
                <span className="srv-lbl">
                  <b>{x.label}</b>
                  <small>
                    {x.user}@{x.host}
                  </small>
                </span>
                {i < 9 && <kbd>{formatCombo(keys[`server:${i + 1}`])}</kbd>}
              </button>
              <button className="srv-x" title="Disconnect this server" onClick={() => (setOpen(false), onClose(x.id))}>
                ✕
              </button>
            </div>
          ))}
          {others.length > 0 && <div className="srv-head">Saved</div>}
          {others.map((p) => (
            <div key={p.id} className="srv-row">
              <button className="srv-main" onClick={pick(() => onAdd(p))}>
                <i className="dot off" />
                <span className="srv-lbl">
                  <b>{p.name}</b>
                  <small>
                    {p.user}@{p.host}
                  </small>
                </span>
              </button>
            </div>
          ))}
          <div className="ctx-sep" />
          <button className="srv-new" onClick={pick(() => onAdd(null))}>
            <span>
              <PlusIcon /> Connect to a server…
            </span>
            <span className="hint">{formatCombo(keys.newServer)}</span>
          </button>
        </div>
      )}
    </div>
  );
}

function Menu({ label, items, className = "", title }) {
  const [open, setOpen] = useState(false);
  const ref = useRef(null);

  useEffect(() => {
    if (!open) return;
    const off = (e) => !ref.current?.contains(e.target) && setOpen(false);
    window.addEventListener("pointerdown", off);
    return () => window.removeEventListener("pointerdown", off);
  }, [open]);

  return (
    <div className={`menu ${className}`} ref={ref}>
      <button className={`menu-btn ${open ? "open" : ""}`} title={title} onClick={() => setOpen(!open)}>
        {label}
      </button>
      {open && (
        <div className="menu-pop">
          {items.map((m, i) =>
            m.sep ? (
              <div key={i} className="ctx-sep" />
            ) : (
              <button
                key={i}
                disabled={m.disabled}
                onClick={() => {
                  setOpen(false);
                  m.run?.();
                }}
              >
                {m.label}
                {m.hint && <span className="hint">{m.hint}</span>}
              </button>
            )
          )}
        </div>
      )}
    </div>
  );
}

/** 3d 4h / 5h 12m / 8m */
export function fmtUptime(secs) {
  const s = Number(secs);
  if (!Number.isFinite(s) || s < 0) return "–";
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  return `${m}m`;
}

export default function TopBar({ session, wins, focusId, elevated, setElevated, onDisconnect, showDesktop, toggleMc, active, servers, activeId, onSwitch, onAddServer, onCloseServer }) {
  const keys = useBindings();
  const toast = useToast();
  const [pref, setPref, resolved] = useThemePref();
  const [info, setInfo] = useState(null);
  const [now, setNow] = useState(new Date());
  const [power, setPower] = useState(null); // "reboot" | "poweroff"
  const [busy, setBusy] = useState(false);
  const cur = wins.find((w) => w.id === focusId && !w.min);

  useEffect(() => {
    let stop = false;
    const tick = () => backend.systemInfo(session.id).then((i) => !stop && setInfo(i)).catch(() => {});
    tick();
    const t = setInterval(tick, 10000);
    const c = setInterval(() => setNow(new Date()), 15000);
    return () => {
      stop = true;
      clearInterval(t);
      clearInterval(c);
    };
  }, [session.id]);

  const runPower = async () => {
    setBusy(true);
    try {
      await backend.powerAction(session.id, power);
      toast(power === "reboot" ? "Rebooting… reconnect in a minute" : "Shutting down…");
      setPower(null);
      setTimeout(onDisconnect, 2500);
    } catch (e) {
      toast(errText(e), "error");
      setBusy(false);
    }
  };

  const themeMenu = [["system", "Auto (match system)"], ["light", "Light"], ["dark", "Dark"]].map(([v, label]) => ({
    label: `${pref === v ? "✓ " : " "}${label}`,
    run: () => setPref(v),
  }));

  const powerMenu = [
    { label: `Signed in as ${session.user}`, disabled: true },
    { sep: true },
    { label: "Reboot…", run: () => (setBusy(false), setPower("reboot")) },
    { label: "Shut Down…", run: () => (setBusy(false), setPower("poweroff")) },
    { sep: true },
    { label: "Disconnect", run: onDisconnect },
  ];

  const mem = Number(info?.memPct);
  const time = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const date = now.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });

  return (
    <div className="topbar" data-tauri-drag-region>
      <div className="tb-left" data-tauri-drag-region>
      <ServerSwitcher session={session} servers={servers} activeId={activeId} active={active} onSwitch={onSwitch} onAdd={onAddServer} onClose={onCloseServer} />
        <button className="menu-btn desk-btn" onClick={showDesktop} title={`Show Desktop (${formatCombo(keys.showDesktop)})`}>
          <svg width="16" height="14" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="13" height="8" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
            <path d="M5 12h5M7.5 9v3" stroke="currentColor" strokeWidth="1.3" />
          </svg>
        </button>
        <button className="menu-btn desk-btn" onClick={toggleMc} title={`All Windows (${formatCombo(keys.missionControl)})`}>
          <svg width="16" height="14" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="8.5" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="1" y="7.5" width="13" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
          </svg>
        </button>
        <span className="tb-title" data-tauri-drag-region>{cur ? cur.title : "Desktop"}</span>
      </div>


      <div className="tb-right" data-tauri-drag-region>
        <span className="stat" title="Memory used">
          MEM <b className={mem > 85 ? "hot" : ""}>{info ? `${info.memPct}%` : "–"}</b>
        </span>
        <span className="stat" title="Load average (1, 5, 15 min)">
          LOAD <b>{info?.load?.split(" ")[0] || "–"}</b>
        </span>
        <span className="stat" title={info?.since ? `Up since ${info.since}` : "Time since the server last booted"}>
          UP <b>{info ? fmtUptime(info.upsecs) : "–"}</b>
        </span>
        <span className="stat" title="Server address">
          {info?.ip || session.host}
        </span>
        {!session.isRoot && (
          <button className={`sudo ${elevated ? "on" : ""}`} onClick={() => setElevated(!elevated)} title={`When on, Files and the Editor run with sudo (${formatCombo(keys.toggleSudo)})`}>
            <LockIcon open={elevated} />
            {elevated ? "Sudo on" : "Sudo off"}
          </button>
        )}
        <span className="clock">
          {date} &nbsp; {time}
        </span>
        <Menu label={resolved === "light" ? <SunIcon /> : <MoonIcon />} items={themeMenu} className="theme" title="Appearance" />
        <Menu label={<PowerIcon />} items={powerMenu} className="power" title="Power" />
        <SysButtons />
      </div>

      {power && (
        <Modal
          title={power === "reboot" ? "Reboot this server?" : "Shut down this server?"}
          onClose={() => !busy && setPower(null)}
          form
          footer={
            <>
              <button className="btn" disabled={busy} onClick={() => setPower(null)}>
                Cancel
              </button>
              <button className="btn danger-fill" disabled={busy} onClick={runPower}>
                {busy ? "Working…" : power === "reboot" ? "Reboot" : "Shut Down"}
              </button>
            </>
          }
        >
          <p>
            {power === "reboot"
              ? "Everything running on the server stops briefly and your connection will close. Reconnect after about a minute."
              : "The server will power off and stay off until it is started again from your hosting provider or the machine itself. Your connection will close."}
          </p>
        </Modal>
      )}
    </div>
  );
}
