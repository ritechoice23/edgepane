import { useEffect, useRef, useState } from "react";
import { api as backend, errText } from "../api.js";
import { useThemePref } from "../theme.js";
import { useToast } from "../components/Toast.jsx";
import Modal from "../components/Modal.jsx";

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

export default function TopBar({ session, wins, focusId, elevated, setElevated, onDisconnect, showDesktop, toggleMc }) {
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
    <div className="topbar">
      <div className="tb-left">
        <button className="menu-btn desk-btn" onClick={showDesktop} title="Show Desktop">
          <svg width="16" height="14" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="13" height="8" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
            <path d="M5 12h5M7.5 9v3" stroke="currentColor" strokeWidth="1.3" />
          </svg>
        </button>
        <button className="menu-btn desk-btn" onClick={toggleMc} title="All Windows (Ctrl+↑)">
          <svg width="16" height="14" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="8.5" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="1" y="7.5" width="13" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
          </svg>
        </button>
        <span className="tb-title">{cur ? cur.title : "Desktop"}</span>
      </div>

      <div className="tb-right">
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
          <button className={`sudo ${elevated ? "on" : ""}`} onClick={() => setElevated(!elevated)} title="When on, Files and the Editor run with sudo">
            {elevated ? "🔓 Sudo on" : "🔒 Sudo off"}
          </button>
        )}
        <span className="clock">
          {date} &nbsp; {time}
        </span>
        <Menu label={resolved === "light" ? <SunIcon /> : <MoonIcon />} items={themeMenu} className="theme" title="Appearance" />
        <Menu label={<PowerIcon />} items={powerMenu} className="power" title="Power" />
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
