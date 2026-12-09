import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import type { NotifAction, WinState } from "./registry.tsx";
import type { Profile, Session, SystemInfo } from "../types/core.ts";
import type { ThemePref } from "../theme.ts";
import { api as backend, errText } from "../api.ts";
import { useThemePref } from "../theme.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { useAlerts, useNotifications } from "../notifications.ts";
import Notifications from "../components/Notifications.tsx";
import SysButtons from "../components/SysButtons.tsx";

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
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <path d="M8 1.8v6M4.6 4a5.2 5.2 0 1 0 6.8 0" />
  </svg>
);

const LockIcon = ({ open }: { open: boolean }) => (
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
interface ServerSwitcherProps {
  session: Session;
  servers: Session[];
  activeId: string | null;
  active: boolean;
  onSwitch: (id: string) => void;
  onAdd: (profile: Profile | null) => void;
  onClose: (id: string) => void;
}

function ServerSwitcher({ session, servers, activeId, active, onSwitch, onAdd, onClose }: ServerSwitcherProps) {
  const keys = useBindings();
  const allAlerts = useAlerts();
  const [open, setOpen] = useState(false);
  const [saved, setSaved] = useState<Profile[]>([]);
  const state = (id: string) => {
    const a = allAlerts.filter((x) => x.conn === id);
    return a.some((x) => x.severity === "crit") ? "bad" : a.length ? "warn" : "";
  };
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    backend.profilesList().then(setSaved).catch(() => {});
    const off = (e: Event) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", off);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", off);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  useEffect(() => {
    if (!active) return;
    const on = (e: Event) => (e as CustomEvent<string>).detail === "serverMenu" && setOpen((o) => !o);
    window.addEventListener("edgepane:action", on);
    return () => window.removeEventListener("edgepane:action", on);
  }, [active]);

  const openIds = new Set(servers.map((x) => x.profileId));
  const others = saved.filter((p) => !openIds.has(p.id));
  const pick = (fn: () => void) => () => {
    setOpen(false);
    fn();
  };

  return (
    <div className="tb-center" ref={ref}>
      <button className={`server-pill ${open ? "open" : ""}`} onClick={() => setOpen(!open)} title={`Switch server (${formatCombo(keys.serverMenu)})`}>
        <i className={`dot ${state(session.id)}`} />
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
                <i className={`dot ${state(x.id)}`} />
                <span className="srv-lbl">
                  <b>{x.label}</b>
                  <small>
                    {x.user}@{x.host}
                  </small>
                </span>
                {i < 9 && <kbd>{formatCombo(keys[`server:${i + 1}`])}</kbd>}
              </button>
              <button className="srv-x" title="Disconnect this server" onClick={() => (setOpen(false), onClose(x.id))}>
                <UiIcon name="close" size={11} />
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

/** The bell: a list of what needs attention, each with a short explanation and a button that goes straight to the fix. */
export function Bell({ onAction }: { onAction: (a: NotifAction) => void }) {
  const { count, crit } = useNotifications();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const off = (e: Event) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", off);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", off);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    <div className="menu bell-wrap" ref={ref}>
      <button className={`menu-btn bell ${open ? "open" : ""} ${count && !crit ? "warn" : ""}`} onClick={() => setOpen(!open)} title={count ? `${count} need attention` : "Notifications"}>
        <UiIcon name="bell" size={15} />
        {count > 0 && <span className="count">{count}</span>}
      </button>
      {open && (
        <div className="menu-pop bell-pop">
          <div className="bell-head">
            <b>Notifications</b>
            {count > 0 && <span className="muted small">{count} need attention</span>}
          </div>
          <Notifications compact onAction={(a) => (setOpen(false), onAction(a))} />
        </div>
      )}
    </div>
  );
}

interface MenuItem {
  label?: string;
  sep?: boolean;
  disabled?: boolean;
  checked?: boolean;
  hint?: string;
  run?: () => void;
}

function Menu({ label, items, className = "", title }: { label: ReactNode; items: MenuItem[]; className?: string; title?: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const off = (e: Event) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", off, true);
    window.addEventListener("keydown", esc);
    window.addEventListener("blur", off);
    return () => {
      window.removeEventListener("pointerdown", off, true);
      window.removeEventListener("keydown", esc);
      window.removeEventListener("blur", off);
    };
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
                {"checked" in m && <span className="menu-chk">{m.checked && <UiIcon name="check" size={12} stroke={2.2} />}</span>}
                <span className="menu-lbl">{m.label}</span>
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
export function fmtUptime(secs: string | number | undefined): string {
  const s = Number(secs);
  if (!Number.isFinite(s) || s < 0) return "–";
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  return `${m}m`;
}

export interface TopBarProps {
  session: Session;
  wins: WinState[];
  focusId: string | null;
  elevated: boolean;
  setElevated: (v: boolean) => void;
  onDisconnect: () => void;
  showDesktop: () => void;
  toggleMc: () => void;
  active: boolean;
  servers: Session[];
  activeId: string | null;
  onSwitch: (id: string) => void;
  onAddServer: (profile: Profile | null) => void;
  onCloseServer: (id: string) => void;
  onHome: () => void;
  onAction: (a: NotifAction) => void;
  onSettings: (section?: string) => void;
  /** Part of the shared desktop api spread in; the bar itself does not use it. */
  openApp?: unknown;
}

export default function TopBar({ session, wins, focusId, elevated, setElevated, onDisconnect, showDesktop, toggleMc, active, servers, activeId, onSwitch, onAddServer, onCloseServer, onHome, onAction, onSettings }: TopBarProps) {
  const keys = useBindings();
  const toast = useToast();
  const [pref, setPref, resolved] = useThemePref();
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [now, setNow] = useState(new Date());
  const [power, setPower] = useState<"reboot" | "poweroff" | null>(null); // "reboot" | "poweroff"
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
    if (!power) return;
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

  const themeChoices: [ThemePref, string][] = [["system", "Auto (match system)"], ["light", "Light"], ["dark", "Dark"]];
  const themeMenu: MenuItem[] = themeChoices.map(([v, label]) => ({
    label,
    checked: pref === v,
    run: () => setPref(v),
  }));

  const powerMenu: MenuItem[] = [
    { label: `Signed in as ${session.user}`, disabled: true },
    ...(session.isRoot ? [] : [{ label: "Run Files and Editor with sudo", checked: elevated, hint: formatCombo(keys.toggleSudo), run: () => setElevated(!elevated) }]),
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
        <button className="menu-btn desk-btn home-btn" onClick={() => onHome()} title={`Home: all your servers (${formatCombo(keys.home)})`}>
          <UiIcon name="home" size={19} />
        </button>
        <ServerSwitcher session={session} servers={servers} activeId={activeId} active={active} onSwitch={onSwitch} onAdd={onAddServer} onClose={onCloseServer} />
        <button className="menu-btn desk-btn" onClick={showDesktop} title={`Show Desktop (${formatCombo(keys.showDesktop)})`}>
          <svg width="16" height="16" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="13" height="8" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
            <path d="M5 12h5M7.5 9v3" stroke="currentColor" strokeWidth="1.3" />
          </svg>
        </button>
        <button className="menu-btn desk-btn" onClick={toggleMc} title={`All Windows (${formatCombo(keys.missionControl)})`}>
          <svg width="16" height="16" viewBox="0 0 15 13" fill="none">
            <rect x="1" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="8.5" y="1" width="5.5" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
            <rect x="1" y="7.5" width="13" height="4.5" rx="1" stroke="currentColor" strokeWidth="1.2" />
          </svg>
        </button>
        <button className="menu-btn desk-btn" onClick={() => window.dispatchEvent(new CustomEvent("edgepane:action", { detail: "spotlight" }))} title={`Search everything (${formatCombo(keys.spotlight)})`} aria-label="Search">
          <UiIcon name="search" size={19} />
        </button>
      </div>


      <div className="tb-right" data-tauri-drag-region>
        <span className="stat" title="Memory used">
          Memory <b className={mem > 85 ? "hot" : ""}>{info ? `${info.memPct}%` : "–"}</b>
        </span>
        <span className="stat" title="Load average (1, 5, 15 min)">
          Load <b>{info?.load?.split(" ")[0] || "–"}</b>
        </span>
        <span className="stat" title={info?.since ? `Up since ${info.since}` : "Time since the server last booted"}>
          Uptime <b>{info ? fmtUptime(info.upsecs) : "–"}</b>
        </span>
        <span className="stat" title="Server address">
          {info?.ip || session.host}
        </span>
        <Bell onAction={onAction} />
        {!session.isRoot && elevated && (
          <button className={`sudo ${elevated ? "on" : ""}`} onClick={() => setElevated(!elevated)} title={`When on, Files and the Editor run with sudo (${formatCombo(keys.toggleSudo)})`}>
            <LockIcon open={elevated} />
            Sudo
          </button>
        )}
        <span className="clock">
          {date} {time}
        </span>
        <button className="menu-btn" onClick={() => onSettings()} title={`Settings (${formatCombo(keys.settings)})`} aria-label="Settings">
          <UiIcon name="config" size={15} />
        </button>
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
