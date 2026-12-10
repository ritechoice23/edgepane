import { useEffect, useRef, useState } from "react";
import { api as backend, errText } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import Modal from "../../components/Modal.tsx";
import { createPortal } from "react-dom";
import ServerTime, { type TimeChange } from "../ServerTime.tsx";
import { fmtOffset, toServerStamp } from "../../lib/servertime.ts";
import type { TimeInfo } from "../../types/manage.ts";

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

/** Date and time in the middle of the bar; click for a month calendar. */
export function ClockCalendar({ now, date, time, server, clock, onChanged }: { now: Date; date: string; time: string; server: { id: string; name: string }; clock: ServerClock | null; onChanged: () => void }) {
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
