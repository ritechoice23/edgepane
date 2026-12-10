import { useState } from "react";
import type { ReactNode } from "react";
import Modal from "../../components/Modal.tsx";
import { JAIL_DEFAULTS, jailSentence, parseDuration, shortDuration, validIp, validIpOrNet } from "../fail2ban.ts";
import type { F2bJail, F2bJailCfg } from "../../types/security.ts";

// -------------------------------------------------------------------- ban

export interface BanDialogProps {
  jails: F2bJail[];
  /** the jail to ban in; asked for when there is more than one and none was chosen */
  jail?: string;
  myIp: string;
  onClose: () => void;
  onBan: (jail: string, ip: string) => void;
}

export function BanDialog({ jails, jail, myIp, onClose, onBan }: BanDialogProps) {
  const [ip, setIp] = useState("");
  const [j, setJ] = useState(jail || jails.find((x) => x.name === "sshd")?.name || jails[0]?.name || "");
  const clean = ip.trim();
  const ok = validIp(clean) && !!j;
  const mine = !!myIp && clean === myIp;
  return (
    <Modal
      title="Ban an IP address"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn danger-fill" disabled={!ok || mine} onClick={() => onBan(j, clean)}>
            Ban
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>IP address</span>
          <input className="mono" autoFocus placeholder="203.0.113.7" value={ip} onChange={(e) => setIp(e.target.value)} onKeyDown={(e) => e.key === "Enter" && ok && !mine && onBan(j, clean)} />
          {clean && !validIp(clean) && <em className="bad-text">That is not a valid IP address. Use a single address like 203.0.113.7 or 2001:db8::1.</em>}
          {mine && <em className="bad-text">That is the address you are connected from. Banning it would lock you out.</em>}
        </label>
        {jails.length > 1 && (
          <label className="field span2">
            <span>Ban it in</span>
            <select value={j} onChange={(e) => setJ(e.target.value)}>
              {jails.map((x) => (
                <option key={x.name} value={x.name}>
                  {x.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      <p className="muted small">The address is blocked for as long as the jail's ban time. You can unban it any time from the Banned tab.</p>
    </Modal>
  );
}

// ------------------------------------------------------------- allow list

export interface AllowDialogProps {
  myIp: string;
  onClose: () => void;
  onAdd: (ip: string) => void;
}

export function AllowDialog({ myIp, onClose, onAdd }: AllowDialogProps) {
  const [ip, setIp] = useState("");
  const clean = ip.trim();
  const ok = validIpOrNet(clean);
  return (
    <Modal
      title="Never ban an address"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onAdd(clean)}>
            Add to allow list
          </button>
        </>
      }
    >
      <label className="field">
        <span>IP address or network</span>
        <input className="mono" autoFocus placeholder="203.0.113.7  ·  10.0.0.0/24" value={ip} onChange={(e) => setIp(e.target.value)} onKeyDown={(e) => e.key === "Enter" && ok && onAdd(clean)} />
        {clean && !ok && <em className="bad-text">Use an address like 203.0.113.7, or a network like 10.0.0.0/24.</em>}
      </label>
      {myIp && (
        <button className="btn sm" onClick={() => setIp(myIp)} style={{ marginTop: 10 }}>
          Use my address ({myIp})
        </button>
      )}
      <p className="muted small">Allowed addresses are never banned, in any jail. Use it for your office, your home, and monitoring services.</p>
    </Modal>
  );
}

// ------------------------------------------------------------------- jail

const BAN_PRESETS: [string, number][] = [
  ["10 min", 600],
  ["1 hour", 3600],
  ["1 day", 86400],
  ["1 week", 604800],
  ["Forever", -1],
];

export interface JailDialogProps {
  name: string;
  /** the running jail, when there is one */
  jail?: F2bJail;
  /** the allow list this jail keeps (saved unchanged) */
  ignore: string[];
  onClose: () => void;
  onSave: (cfg: F2bJailCfg) => void;
}

export function JailDialog({ name, jail, ignore, onClose, onSave }: JailDialogProps) {
  const [ban, setBan] = useState(shortDuration(jail?.banTime ?? JAIL_DEFAULTS.banTime));
  const [find, setFind] = useState(shortDuration(jail?.findTime ?? JAIL_DEFAULTS.findTime));
  const [tries, setTries] = useState(String(jail?.maxRetry ?? JAIL_DEFAULTS.maxRetry));
  const banSecs = parseDuration(ban);
  const findSecs = parseDuration(find);
  const maxRetry = /^\d+$/.test(tries.trim()) ? Number(tries.trim()) : NaN;
  const ok = banSecs !== null && findSecs !== null && findSecs > 0 && maxRetry >= 1 && maxRetry <= 1000;
  const sentence = ok ? jailSentence(banSecs, findSecs, maxRetry) : "";
  return (
    <Modal
      title={jail ? `Settings for ${name}` : `Turn on ${name}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave({ enabled: true, banTime: banSecs!, findTime: findSecs!, maxRetry, ignore })}>
            {jail ? "Save" : "Turn on"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <div className="field span2">
          <span>Ban for</span>
          <div className="row-inline">
            <input className="mono" value={ban} onChange={(e) => setBan(e.target.value)} placeholder="1h" />
          </div>
          <div className="perm-presets">
            {BAN_PRESETS.map(([t, s]) => (
              <button key={t} className={`btn sm ${banSecs === s ? "primary" : ""}`} onClick={() => setBan(shortDuration(s))}>
                {t}
              </button>
            ))}
          </div>
          {ban && banSecs === null && <em className="bad-text">Use a time like 10m, 1h, 1d or 1w, or “forever”.</em>}
        </div>
        <label className="field">
          <span>Failed attempts allowed</span>
          <input className="mono" inputMode="numeric" value={tries} onChange={(e) => setTries(e.target.value)} />
          {tries && !(maxRetry >= 1 && maxRetry <= 1000) && <em className="bad-text">Enter a number from 1 to 1000.</em>}
        </label>
        <label className="field">
          <span>…within</span>
          <input className="mono" value={find} onChange={(e) => setFind(e.target.value)} placeholder="10m" />
          {find && (findSecs === null || findSecs < 1) && <em className="bad-text">Use a time like 10m or 1h.</em>}
        </label>
      </div>
      {sentence && <div className="perm-sum">{sentence}</div>}
      {banSecs === -1 && <div className="warn-box">Addresses banned “forever” stay banned until you unban them here, even after a restart.</div>}
      {jail?.source && <p className="muted small">Watching: {jail.source}</p>}
      {!jail && ignore.length > 0 && <p className="muted small">Your current address ({ignore.join(", ")}) is added to the allow list, so you cannot lock yourself out.</p>}
    </Modal>
  );
}

// ---------------------------------------------------------------- confirm

export interface ConfirmDialogProps {
  title: string;
  confirm: string;
  danger?: boolean;
  onClose: () => void;
  onConfirm: () => void;
  children: ReactNode;
}

export function ConfirmDialog({ title, confirm, danger, onClose, onConfirm, children }: ConfirmDialogProps) {
  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className={`btn ${danger ? "danger-fill" : "primary"}`} onClick={onConfirm}>
            {confirm}
          </button>
        </>
      }
    >
      <p className="muted">{children}</p>
    </Modal>
  );
}
