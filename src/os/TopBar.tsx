import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import type { AppId, NotifAction, OpenApp } from "./registry.tsx";
import type { Profile, Session, SystemInfo } from "../types/core.ts";
import { api as backend, errText } from "../api.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { useNotifications } from "../notifications.ts";
import Notifications from "../components/Notifications.tsx";
import { serverWall } from "../lib/servertime.ts";
import { CloseIcon, MaxIcon, MinIcon, RestoreIcon, useWindowControls } from "../components/SysButtons.tsx";
import { ServerSwitcher } from "./topbar/ServerSwitcher.tsx";
import type { Accent } from "../lib/accent.ts";
import { ClockCalendar } from "./topbar/ClockCalendar.tsx";
import { UserMenu } from "./topbar/UserMenu.tsx";
import type { ServerClock } from "./topbar/ClockCalendar.tsx";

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
  icon?: ReactNode;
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
                {m.icon && <span className="menu-ico">{m.icon}</span>}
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
  elevated: boolean;
  setElevated: (v: boolean) => void;
  /** the user Files and the Editor act as while sudo is on; null is root */
  runAs: string | null;
  setRunAs: (user: string | null) => void;
  onDisconnect: () => void;
  showDesktop: () => void;
  toggleMc: () => void;
  active: boolean;
  servers: Session[];
  activeId: string | null;
  onSwitch: (id: string) => void;
  onAddServer: (profile: Profile | null) => void;
  onCloseServer: (id: string) => void;
  onAccent: (id: string, accent: Accent) => void;
  onHome: () => void;
  onAction: (a: NotifAction) => void;
  onSettings: (section?: string) => void;
  openApp: OpenApp;
}

export default function TopBar({ session, elevated, setElevated, runAs, setRunAs, onDisconnect, showDesktop, toggleMc, active, servers, activeId, onSwitch, onAddServer, onCloseServer, onAccent, onHome, onAction, openApp }: TopBarProps) {
  const keys = useBindings();
  const toast = useToast();
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [now, setNow] = useState(new Date());
  const [clock, setClock] = useState<ServerClock | null>(null);
  const [power, setPower] = useState<"reboot" | "poweroff" | null>(null); // "reboot" | "poweroff"
  const [busy, setBusy] = useState(false);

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

  const loadClock = useCallback(() => {
    backend.timeInfo(session.id).then((info) => setClock({ info, skew: info.epoch * 1000 - Date.now() })).catch(() => {});
  }, [session.id]);
  useEffect(() => {
    loadClock();
    const t = setInterval(loadClock, 60000);
    return () => clearInterval(t);
  }, [loadClock]);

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

  const win = useWindowControls();
  const powerMenu: MenuItem[] = [
    { label: "Reboot…", run: () => (setBusy(false), setPower("reboot")) },
    { label: "Shut Down…", run: () => (setBusy(false), setPower("poweroff")) },
    { sep: true },
    { label: "Disconnect", run: onDisconnect },
    ...(win.available
      ? [
          { sep: true },
          { label: "Minimize EdgePane", icon: <MinIcon />, run: win.minimize },
          { label: win.max ? "Exit full screen" : "Full screen", icon: win.max ? <RestoreIcon /> : <MaxIcon />, run: win.toggleMax },
          { label: "Quit EdgePane", icon: <CloseIcon />, run: win.requestQuit },
        ]
      : []),
  ];

  const openMonitor = () => openApp?.("monitor");
  const mem = Number(info?.memPct);
  // The bar shows the server's time (in its own zone), not this computer's, once the server has answered.
  const wall = clock ? serverWall(now, clock.skew, clock.info.offset) : now;
  const time = wall.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const date = wall.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });

  return (
    <div className="topbar" data-tauri-drag-region>
      <div className="tb-left" data-tauri-drag-region>
        <button className="menu-btn desk-btn home-btn" onClick={() => onHome()} title={`Home: all your servers (${formatCombo(keys.home)})`}>
          <UiIcon name="home" size={19} />
        </button>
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
        <ServerSwitcher session={session} servers={servers} activeId={activeId} active={active} onSwitch={onSwitch} onAdd={onAddServer} onClose={onCloseServer} onAccent={onAccent} />
      </div>

      <ClockCalendar now={wall} date={date} time={time} server={{ id: session.id, name: session.label }} clock={clock} onChanged={loadClock} />

      <div className="tb-right" data-tauri-drag-region>
        <button className="stats" onClick={openMonitor} title="Open System Monitor">
          <span className="stat stat-mem" title="Memory used">
            Memory <b className={mem > 85 ? "hot" : ""}>{info ? `${info.memPct}%` : "–"}</b>
          </span>
          <span className="stat stat-load" title="Load average (1, 5, 15 min)">
            Load <b>{info?.load?.split(" ")[0] || "–"}</b>
          </span>
          <span className="stat stat-up" title={info?.since ? `Up since ${info.since}` : "Time since the server last booted"}>
            Uptime <b>{info ? fmtUptime(info.upsecs) : "–"}</b>
          </span>
        </button>
        {((!session.isRoot && elevated) || runAs) && (
          <button
            className="sudo on"
            onClick={() => (session.isRoot ? setRunAs(null) : setElevated(false))}
            title={session.isRoot ? `Files and the Editor are acting as ${runAs}. Click to go back to root.` : `Files and the Editor run with sudo${runAs ? ` as ${runAs}` : ""}. Click to turn it off (${formatCombo(keys.toggleSudo)})`}
          >
            <LockIcon open />
            {runAs ? `Sudo · ${runAs}` : "Sudo"}
          </button>
        )}
        <Bell onAction={onAction} />
        <UserMenu session={session} elevated={elevated} setElevated={setElevated} runAs={runAs} setRunAs={setRunAs} openApp={openApp} />
        <Menu label={<PowerIcon />} items={powerMenu} className="power" title="Power" />
        {win.quitDialog}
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
