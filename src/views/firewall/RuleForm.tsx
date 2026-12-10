import { useState } from "react";
import Modal from "../../components/Modal.tsx";
import { ACTION_TEXT, SERVICES, isDbPort, portCovers, validAddr, validPorts } from "../firewall.ts";
import type { FwAction, FwRule, FwStatus, NewRule } from "../../types/security.ts";

/** Form values of the rule dialog. */
interface RuleFormState {
  action: FwAction;
  direction: "in" | "out";
  preset: string;
  port: string;
  proto: string;
  scope: "any" | "ip";
  from: string;
  comment: string;
}

/** What the dialog opens with; `editing` is the rule being edited, when there is one. */
export type RuleDraft = Partial<RuleFormState> & { editing?: FwRule };

export interface RuleFormProps {
  fw: FwStatus;
  sshPorts: number[];
  initial: RuleDraft;
  editing: boolean;
  onClose: () => void;
  onSave: (rule: NewRule) => void;
}

export function RuleForm({ fw, sshPorts, initial, editing, onClose, onSave }: RuleFormProps) {
  const ufw = fw.backend === "ufw";
  const [f, setF] = useState<RuleFormState>({ action: "allow", direction: "in", preset: "", port: "", proto: "tcp", scope: "any", from: "", comment: "", ...initial });
  const set = <K extends keyof RuleFormState>(k: K, v: RuleFormState[K]) => setF((p) => ({ ...p, [k]: v }));

  const pick = (id: string) => {
    const s = SERVICES.find((x) => x.id === id);
    setF((p) => (s ? { ...p, preset: id, port: s.port, proto: s.proto || "", comment: p.comment || s.short } : { ...p, preset: "" }));
  };

  const portsOk = validPorts(f.port);
  const addrOk = f.scope === "any" || validAddr(f.from);
  const needsProto = !f.proto && (f.port.includes(",") || /[-:]/.test(f.port));
  const hasTarget = f.port.trim() || f.scope === "ip";
  const ok = portsOk && addrOk && hasTarget && !needsProto && !(f.scope === "ip" && !f.from.trim());

  const blocksSsh = f.direction === "in" && (f.action === "deny" || f.action === "reject") && f.port.trim() && portsOk && f.scope === "any" && sshPorts.some((p) => portCovers(f.port, p));
  const publicDb = f.action === "allow" && f.direction === "in" && f.scope === "any" && f.port.split(",").some((p) => isDbPort(p.trim()));

  const actions: Array<[FwAction, string, string]> = [
    ["allow", "Allow", "Let this traffic through"],
    ["deny", "Block", "Silently drop it"],
    ["reject", "Reject", "Drop and tell the sender"],
    ...(ufw ? [["limit", "Rate-limit", "Allow, but slow down abusers"] satisfies [FwAction, string, string]] : []),
  ];
  const dir = f.direction === "in" ? "incoming" : "outgoing";
  const what = f.port.trim() ? `${(f.proto || "TCP and UDP").toUpperCase()} port ${f.port.trim()}` : "all traffic";
  const who = f.scope === "ip" ? (f.from.trim() || "…") : "anywhere";
  const sentence = `${ACTION_TEXT[f.action]} ${dir} ${what} ${f.direction === "in" ? "from" : "to"} ${who}`;

  return (
    <Modal
      title={editing ? "Edit firewall rule" : "Add firewall rule"}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave({ action: f.action, direction: f.direction, proto: f.proto, port: f.port.trim(), from: f.scope === "ip" ? f.from.trim() : "", comment: f.comment.trim() })}>
            {editing ? "Save changes" : "Add rule"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <div className="field span2">
          <span>What should happen?</span>
          <div className="kind-row">
            {actions.map(([k, t, d]) => (
              <button key={k} className={`kind ${f.action === k ? "on" : ""}`} onClick={() => set("action", k)}>
                <b>{t}</b>
                <small>{d}</small>
              </button>
            ))}
          </div>
        </div>

        {ufw && (
          <div className="field">
            <span>Direction</span>
            <div className="seg">
              <button className={f.direction === "in" ? "on" : ""} onClick={() => set("direction", "in")}>
                Incoming
              </button>
              <button className={f.direction === "out" ? "on" : ""} disabled={f.action === "limit"} onClick={() => set("direction", "out")}>
                Outgoing
              </button>
            </div>
          </div>
        )}

        <label className="field">
          <span>Service</span>
          <select value={f.preset} onChange={(e) => pick(e.target.value)}>
            <option value="">Custom port…</option>
            {SERVICES.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name} · {s.port}
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>Port(s)</span>
          <input className="mono" placeholder="80  ·  8000-8100  ·  80,443" value={f.port} onChange={(e) => setF((p) => ({ ...p, port: e.target.value, preset: "" }))} />
          {!portsOk && <em className="bad-text">Use numbers 1–65535, like 80, 8000-8100 or 80,443.</em>}
          {portsOk && needsProto && <em className="bad-text">Port lists and ranges need TCP or UDP.</em>}
        </label>

        <div className="field">
          <span>Protocol</span>
          <div className="seg">
            {[
              ["tcp", "TCP"],
              ["udp", "UDP"],
              ["", "Both"],
            ].map(([k, t]) => (
              <button key={k} className={f.proto === k ? "on" : ""} onClick={() => set("proto", k)}>
                {t}
              </button>
            ))}
          </div>
        </div>

        <div className="field span2">
          <span>{f.direction === "in" ? "From where?" : "To where?"}</span>
          <div className="seg">
            <button className={f.scope === "any" ? "on" : ""} onClick={() => set("scope", "any")}>
              Anywhere
            </button>
            <button className={f.scope === "ip" ? "on" : ""} onClick={() => set("scope", "ip")}>
              One address or network
            </button>
          </div>
          {f.scope === "ip" && (
            <>
              <input autoFocus className="mono" placeholder="203.0.113.7  or  10.0.0.0/24" value={f.from} onChange={(e) => set("from", e.target.value)} />
              {f.from && !addrOk && <em className="bad-text">That is not a valid IP address or network.</em>}
            </>
          )}
        </div>

        <label className="field span2">
          <span>Note (optional)</span>
          <input placeholder="Why this rule exists" maxLength={60} value={f.comment} onChange={(e) => set("comment", e.target.value)} />
        </label>

        <div className="field span2 sched-preview">
          <span>Summary</span>
          <b>{hasTarget ? sentence : "Choose a port or an address"}</b>
        </div>
        {blocksSsh && <div className="error-box span2">This would block SSH, which is how this app connects. You would lose access to the server.</div>}
        {publicDb && <div className="warn-box span2">Databases are almost never meant to be open to the whole internet. Consider limiting this to one address or network.</div>}
      </div>
    </Modal>
  );
}
