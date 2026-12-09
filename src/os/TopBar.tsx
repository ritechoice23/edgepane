import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import type { AppId, NotifAction, WinState } from "./registry.tsx";
import type { Profile, Session, SystemInfo } from "../types/core.ts";
import { api as backend, errText } from "../api.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { useAlerts, useNotifications } from "../notifications.ts";
import Notifications from "../components/Notifications.tsx";
import { createPortal } from "react-dom";
import ServerTime, { type TimeChange } from "./ServerTime.tsx";
import { fmtOffset, serverWall, toServerStamp } from "../lib/servertime.ts";
import type { TimeInfo } from "../types/manage.ts";
import { CloseIcon, MaxIcon, MinIcon, RestoreIcon, useWindowControls } from "../components/SysButtons.tsx";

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
    const off = (e: Event) => !ref.current?.contains(e.target as Node) && !(e.target as Element | null)?.closest?.(".overlay") && setOpen(false);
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

/** Date and time in the middle of the bar; click for a month calendar. */
/** What the server's clock reads, and how far it is from this computer (measured when it was read). */
export interface ServerClock {
  info: TimeInfo;
  skew: number;
}

function describeChange(c: TimeChange, name: string, info: TimeInfo, current: string): { title: string; lines: string[] } {
  if (c.kind === "zone") {
    return { title: "Change the time zone?", lines: [`Server: ${name}`, `Time zone: ${info.zone} → ${c.zone}`, "Logs, scheduled tasks and timestamps on the server will use the new zone."] };
  }
  if (c.kind === "ntp") {
    return c.on
      ? { title: "Turn on automatic time?", lines: [`Server: ${name}`, "The server will set its clock from the internet and keep it correct."] }
      : { title: "Turn off automatic time?", lines: [`Server: ${name}`, "The clock will no longer be corrected and can drift over time."] };
  }
  return {
    title: "Set the server clock?",
    lines: [`Server: ${name}`, `Clock: ${current} → ${c.stamp}`, "Automatic time sync will be turned off so the new time stays.", "Changing the clock can affect scheduled tasks, certificates and logins that depend on accurate time."],
  };
}

function ClockCalendar({ now, date, time, server, clock, onChanged }: { now: Date; date: string; time: string; server: { id: string; name: string }; clock: ServerClock | null; onChanged: () => void }) {
  const toast = useToast();
  const [zones, setZones] = useState<string[] | null>(null);
  const [pending, setPending] = useState<TimeChange | null>(null);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState(false);

  // The zone list is only fetched when the popup is first opened.
  useEffect(() => {
    if (open && clock?.info.canSet && !zones) backend.timeZones(server.id).then(setZones).catch(() => setZones([]));
  }, [open, clock?.info.canSet, zones, server.id]);

  const apply = async () => {
    if (!pending) return;
    setBusy(true);
    try {
      if (pending.kind === "zone") await backend.timeSetZone(server.id, pending.zone);
      else if (pending.kind === "ntp") await backend.timeSetNtp(server.id, pending.on);
      else await backend.timeSetClock(server.id, pending.stamp);
      toast(pending.kind === "zone" ? "Time zone changed" : pending.kind === "ntp" ? (pending.on ? "Automatic time is on" : "Automatic time is off") : "Server clock set");
      setPending(null);
      onChanged();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };
  const [view, setView] = useState(() => new Date(now.getFullYear(), now.getMonth(), 1));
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

  const toggle = () => {
    if (!open) setView(new Date(now.getFullYear(), now.getMonth(), 1));
    setOpen(!open);
  };
  const first = new Date(view.getFullYear(), view.getMonth(), 1);
  const days = new Date(view.getFullYear(), view.getMonth() + 1, 0).getDate();
  const cells: (number | null)[] = [...Array(first.getDay()).fill(null), ...Array.from({ length: days }, (_, i) => i + 1)];
  const isToday = (d: number) => d === now.getDate() && view.getMonth() === now.getMonth() && view.getFullYear() === now.getFullYear();
  const step = (n: number) => setView(new Date(view.getFullYear(), view.getMonth() + n, 1));
  const weekdays = Array.from({ length: 7 }, (_, i) => new Date(2023, 0, 1 + i).toLocaleDateString([], { weekday: "narrow" }));

  return (
    <div className="clock-wrap" ref={ref}>
      <button className={`clock ${open ? "open" : ""}`} onClick={toggle} title={clock ? `${server.name} time · ${clock.info.zone} (${fmtOffset(clock.info.offset)})` : "Calendar"}>
        <span className="clock-date">{date}</span> <span>{time}</span>
      </button>
      {open && (
        <div className="menu-pop cal-pop">
          <div className="cal-head">
            <button onClick={() => step(-1)} aria-label="Previous month">‹</button>
            <b>{view.toLocaleDateString([], { month: "long", year: "numeric" })}</b>
            <button onClick={() => step(1)} aria-label="Next month">›</button>
          </div>
          <div className="cal-grid">
            {weekdays.map((w, i) => (
              <span key={i} className="cal-dow">{w}</span>
            ))}
            {cells.map((d, i) => (
              <span key={i} className={`cal-day ${d && isToday(d) ? "today" : ""}`}>{d}</span>
            ))}
          </div>
          <button className="cal-today" onClick={() => setView(new Date(now.getFullYear(), now.getMonth(), 1))}>Today</button>
          {clock && <ServerTime name={server.name} info={clock.info} wall={now} zones={zones} onChange={setPending} />}
        </div>
      )}
      {pending && clock &&
        createPortal(
          (() => {
            const d = describeChange(pending, server.name, clock.info, toServerStamp(now));
            return (
              <Modal
                title={d.title}
                onClose={() => !busy && setPending(null)}
                footer={
                  <>
                    <button className="btn ghost" disabled={busy} onClick={() => setPending(null)}>Cancel</button>
                    <button className="btn primary" disabled={busy} onClick={apply}>{busy ? "Applying…" : "Apply"}</button>
                  </>
                }
              >
                {d.lines.map((l, i) => <p key={i}>{l}</p>)}
              </Modal>
            );
          })(),
          document.body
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
  openApp?: (app: AppId) => void;
}

export default function TopBar({ session, wins, focusId, elevated, setElevated, onDisconnect, showDesktop, toggleMc, active, servers, activeId, onSwitch, onAddServer, onCloseServer, onHome, onAction, openApp }: TopBarProps) {
  const keys = useBindings();
  const toast = useToast();
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [now, setNow] = useState(new Date());
  const [clock, setClock] = useState<ServerClock | null>(null);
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
    { label: `Signed in as ${session.user}`, disabled: true },
    ...(session.isRoot ? [] : [{ label: "Run Files and Editor with sudo", checked: elevated, hint: formatCombo(keys.toggleSudo), run: () => setElevated(!elevated) }]),
    { sep: true },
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
        {!session.isRoot && elevated && (
          <button className={`sudo ${elevated ? "on" : ""}`} onClick={() => setElevated(!elevated)} title={`When on, Files and the Editor run with sudo (${formatCombo(keys.toggleSudo)})`}>
            <LockIcon open={elevated} />
            Sudo
          </button>
        )}
        <Bell onAction={onAction} />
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
