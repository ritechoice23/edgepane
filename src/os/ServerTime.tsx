import { useState } from "react";
import type { TimeInfo } from "../types/manage.ts";
import { fmtOffset, fromInputValue, toInputValue } from "../lib/servertime.ts";

/** One change to the server's clock, asked for here and confirmed by the clock before it is applied. */
export type TimeChange = { kind: "zone"; zone: string } | { kind: "ntp"; on: boolean } | { kind: "clock"; stamp: string };

interface Props {
  name: string;
  info: TimeInfo;
  /** the server's wall-clock time right now */
  wall: Date;
  /** every zone the server knows, once loaded */
  zones: string[] | null;
  onChange: (c: TimeChange) => void;
}

/** The "Server time" part of the clock popup: see the zone, switch sync, pick a zone, set the clock. */
export default function ServerTime({ name, info, wall, zones, onChange }: Props) {
  const [manual, setManual] = useState(() => toInputValue(wall));
  const stamp = fromInputValue(manual);
  const options = zones && zones.includes(info.zone) ? zones : [info.zone, ...(zones || [])];

  return (
    <div className="srv-time">
      <div className="srv-time-head">
        <b>Server time</b>
        <span title={name}>{name}</span>
      </div>
      <div className="srv-time-zone">
        {info.zone} · {fmtOffset(info.offset)}
      </div>

      {!info.canSet ? (
        <p className="srv-time-note">This server doesn’t use systemd, so its time and time zone can’t be changed from here.</p>
      ) : (
        <>
          <label className="srv-time-row">
            <span>Time zone</span>
            <select value={info.zone} onChange={(e) => e.target.value !== info.zone && onChange({ kind: "zone", zone: e.target.value })} disabled={!zones}>
              {options.map((z) => (
                <option key={z} value={z}>
                  {z}
                </option>
              ))}
            </select>
          </label>

          <div className="srv-time-row">
            <span>
              Set time automatically
              <small>{info.ntp ? (info.synced ? "On · clock is synchronised" : "On · waiting to synchronise") : "Off · the clock can drift"}</small>
            </span>
            <button className={`switch ${info.ntp ? "on" : ""}`} aria-pressed={info.ntp} aria-label="Set time automatically" onClick={() => onChange({ kind: "ntp", on: !info.ntp })}>
              <i />
            </button>
          </div>

          <div className="srv-time-set">
            <span>Set date and time</span>
            <div>
              <input type="datetime-local" step={1} value={manual} onChange={(e) => setManual(e.target.value)} aria-label="New server date and time" />
              <button className="btn" disabled={!stamp} onClick={() => stamp && onChange({ kind: "clock", stamp })}>
                Set…
              </button>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
