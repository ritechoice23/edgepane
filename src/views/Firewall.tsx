import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import { ACTION_TEXT, SERVICES, editable, exposure, isAnywhere, isDbPort, portCovers, rulePorts, ruleTitle, ruleToForm, sameApartFromNote, serviceName, touchesSsh, validAddr, validPorts } from "./firewall.ts";

import type { AppViewProps } from "../os/registry.tsx";
import type { FwAction, FwBackend, FwDefaultDirection, FwPolicy, FwRule, FwStatus, Listening, NewRule } from "../types/security.ts";

const BACKEND_NAME: Partial<Record<FwBackend, string>> = { ufw: "UFW", firewalld: "firewalld" };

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
type RuleDraft = Partial<RuleFormState> & { editing?: FwRule };

type Confirm =
  | { kind: "off" }
  | { kind: "open-all" }
  | { kind: "ssh"; rule: FwRule }
  | { kind: "ssh-edit"; old: FwRule; next: NewRule };

const isPolicy = (v: string): v is FwPolicy => v === "allow" || v === "deny" || v === "reject";

type FwTab = "rules" | "ports" | "banned";

// ---------------------------------------------------------------- add rule

export interface RuleFormProps {
  fw: FwStatus;
  sshPorts: number[];
  initial: RuleDraft;
  editing: boolean;
  onClose: () => void;
  onSave: (rule: NewRule) => void;
}

function RuleForm({ fw, sshPorts, initial, editing, onClose, onSave }: RuleFormProps) {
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

// -------------------------------------------------------------------- app

export interface FirewallProps extends Pick<AppViewProps, "session" | "active"> {}

export default function Firewall({ session, active }: FirewallProps) {
  const toast = useToast();
  const id = session.id;
  const [fw, setFw] = useState<FwStatus | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<FwTab>("rules");
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState<RuleDraft | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [q, setQ] = useState("");

  const load = useCallback(async () => {
    try {
      setFw(await api.fwStatus(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const { job, running, start, dismiss } = useJob((ok) => {
    toast(ok ? "Firewall installed" : "That did not finish — see the log", ok ? "info" : "error");
    load();
  });

  const sshPorts = useMemo(() => (fw?.sshPorts?.length ? fw.sshPorts : [session.port]), [fw, session.port]);
  const sshPort = sshPorts[0];

  /** Run a change, then refresh. */
  const act = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) toast(ok);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
      load();
    }
  };

  if (!fw) {
    return (
      <div className="page">
        {error ? <div className="error-box pre">{error}</div> : <div className="empty-state">Checking the firewall…</div>}
        {error && (
          <button className="btn" onClick={load}>
            Try again
          </button>
        )}
      </div>
    );
  }

  const addRule = (rule: NewRule) => act(() => api.fwAdd(id, fw.backend, fw.zone, rule), "Rule added");
  /** There is no in-place edit in UFW/firewalld: apply the new rule, then drop the old one (never a gap). */
  const editRule = (old: FwRule, n: NewRule) =>
    act(async () => {
      if (sameApartFromNote(old, n)) {
        await api.fwRemove(id, fw.backend, fw.zone, old.refs);
        await api.fwAdd(id, fw.backend, fw.zone, n);
      } else {
        await api.fwAdd(id, fw.backend, fw.zone, n);
        await api.fwRemove(id, fw.backend, fw.zone, old.refs);
      }
    }, "Rule updated");
  const doRemove = (r: FwRule) => act(() => api.fwRemove(id, fw.backend, fw.zone, r.refs), "Rule removed");
  const removeRule = (r: FwRule) => (fw.active && touchesSsh(r, sshPorts) ? setConfirm({ kind: "ssh", rule: r }) : doRemove(r));
  const toggle = (on: boolean) => (on ? act(() => api.fwEnable(id, fw.backend, fw.zone, true, sshPort), "Firewall is on") : setConfirm({ kind: "off" }));
  const setDefault = (direction: FwDefaultDirection, policy: FwPolicy) => {
    if (direction === "incoming" && policy === "allow") return setConfirm({ kind: "open-all" });
    act(() => api.fwDefault(id, direction, policy, sshPort), "Default updated");
  };

  const pkg = fw && ["dnf", "yum", "zypper"].includes(fw.pm) ? "firewalld" : "ufw";
  const install = () => start(`Installing ${pkg}`, (jid) => api.appInstall(id, jid, fw.pm, [pkg]));

  const none = fw.backend === "none";
  const open = fw.defaultIn === "allow";
  const tone = none || !fw.active ? "bad" : open ? "warn" : "ok";
  const title = none ? "No firewall installed" : !fw.active ? "Firewall is off" : open ? "Firewall is on, but wide open" : "Firewall is protecting this server";
  const sub = none
    ? "Nothing is filtering traffic, so every service on this server is reachable."
    : !fw.active
      ? "Every service on this server is reachable from the internet."
      : open
        ? "Incoming traffic is allowed by default. Switch the default to Deny and allow only what you need."
        : `${fw.rules.length} rule${fw.rules.length === 1 ? "" : "s"} · incoming ${fw.defaultIn === "deny" ? "denied" : fw.defaultIn} by default`;

  const rules = fw.rules.filter((r) => !q || `${ruleTitle(r)} ${rulePorts(r)} ${r.from} ${r.comment}`.toLowerCase().includes(q.toLowerCase()));
  const ports = fw.listening.filter((l) => !q || `${l.port} ${l.process} ${serviceName(l.port, l.proto)}`.toLowerCase().includes(q.toLowerCase()));
  const banned = fw.jails.reduce((n, j) => n + j.banned.length, 0);

  const blockPort = (l: Listening) => addRule({ action: "deny", direction: "in", proto: l.proto, port: String(l.port), from: "", comment: "" });
  const allowPort = (l: Listening) => addRule({ action: "allow", direction: "in", proto: l.proto, port: String(l.port), from: "", comment: serviceName(l.port, l.proto) || l.process });

  return (
    <div className="page fw">
      <div className="upd-hero">
        <div className={`upd-badge ${tone}`}>
          <UiIcon name="firewall" size={28} stroke={1.5} />
        </div>
        <div className="grow">
          <h2>{title}</h2>
          <div className="muted">
            {sub}
            {!none && ` · ${BACKEND_NAME[fw.backend]}${fw.zone ? ` (${fw.zone} zone)` : ""}`}
          </div>
        </div>
        {none ? (
          fw.pm && (
            <button className="btn primary" disabled={running} onClick={install}>
              Install {pkg === "ufw" ? "UFW" : "firewalld"}
            </button>
          )
        ) : (
          <label className="switch-row" title={fw.active ? "Turn the firewall off" : "Turn the firewall on"}>
            <span className="muted">{fw.active ? "On" : "Off"}</span>
            <button className={`switch ${fw.active ? "on" : ""}`} disabled={busy} onClick={() => toggle(!fw.active)} aria-label="Firewall">
              <i />
            </button>
          </label>
        )}
      </div>

      {error && <div className="error-box pre">{error}</div>}
      <JobPanel job={job} onDismiss={dismiss} />
      {!fw.active && !none && <div className="warn-box">Turning it on first allows SSH (port {sshPort}) so you stay connected, then applies your rules.</div>}

      {!none && (
        <>
          <div className="cron-bar">
            <div className="seg">
              <button className={tab === "rules" ? "on" : ""} onClick={() => setTab("rules")}>
                Rules
              </button>
              <button className={tab === "ports" ? "on" : ""} onClick={() => setTab("ports")}>
                Open ports
              </button>
              {fw.fail2ban && (
                <button className={tab === "banned" ? "on" : ""} onClick={() => setTab("banned")}>
                  Banned{banned ? ` (${banned})` : ""}
                </button>
              )}
            </div>
            <div className="head-actions">
              {tab !== "banned" && <input className="search" placeholder="Filter…" value={q} onChange={(e) => setQ(e.target.value)} />}
              <button className="btn" onClick={load} disabled={busy}>
                <UiIcon name="refresh" size={14} />
              </button>
              {tab === "rules" && (
                <button className="btn primary" onClick={() => setAdding({})}>
                  <UiIcon name="plus" size={13} stroke={2.2} /> Add rule
                </button>
              )}
            </div>
          </div>

          {tab === "rules" && (
            <>
              {fw.backend === "ufw" ? (
                <div className="fw-defaults">
                  <label>
                    <span className="muted">Incoming by default</span>
                    <select value={fw.defaultIn} disabled={busy} onChange={(e) => isPolicy(e.target.value) && setDefault("incoming", e.target.value)}>
                      <option value="deny">Deny (recommended)</option>
                      <option value="reject">Reject</option>
                      <option value="allow">Allow everything</option>
                    </select>
                  </label>
                  <label>
                    <span className="muted">Outgoing by default</span>
                    <select value={fw.defaultOut} disabled={busy} onChange={(e) => isPolicy(e.target.value) && setDefault("outgoing", e.target.value)}>
                      <option value="allow">Allow (recommended)</option>
                      <option value="deny">Deny</option>
                      <option value="reject">Reject</option>
                    </select>
                  </label>
                </div>
              ) : (
                <div className="fw-defaults">
                  <span className="muted">Rules here apply to the “{fw.zone}” zone. Anything not listed is {open ? "allowed" : "refused"}.</span>
                </div>
              )}
              {!fw.active && fw.backend === "ufw" && (
                <div className="warn-box">UFW only lists rules while it is on. Rules you add now are saved and take effect when you turn it on.</div>
              )}
              <div className="cron-list">
                {rules.map((r) => {
                  const ports = rulePorts(r);
                  const detail = [r.proto && ports ? `${ports}/${r.proto}` : ports, isAnywhere(r.from) ? (r.direction === "in" ? "from anywhere" : "to anywhere") : `${r.direction === "in" ? "from" : "to"} ${r.from}`].filter(Boolean).join(" · ");
                  return (
                    <div key={r.refs.map((x) => x.text).join("|")} className="cron-row">
                      <span className={`fw-act ${r.action}`}>{ACTION_TEXT[r.action]}</span>
                      <div className="cron-main">
                        <div className="cron-when">
                          {ruleTitle(r)} {r.comment && r.comment !== ruleTitle(r) && <span className="cron-note">· {r.comment}</span>}
                        </div>
                        <div className="cron-cmd">{detail}</div>
                      </div>
                      <div className="fw-tags">
                        {r.direction !== "in" && <span className="pill">{r.direction === "out" ? "outgoing" : "forwarded"}</span>}
                        {r.family !== "both" && <span className="pill">{r.family === "v6" ? "IPv6" : "IPv4"} only</span>}
                      </div>
                      <button className="tbtn" title={editable(r) ? "Edit rule" : "Named profiles can only be removed"} disabled={busy || !editable(r)} onClick={() => setAdding({ editing: r, ...ruleToForm(r) })}>
                        <UiIcon name="edit" size={15} />
                      </button>
                      <button className="tbtn danger" title="Remove rule" disabled={busy} onClick={() => removeRule(r)}>
                        <UiIcon name="trash" size={15} />
                      </button>
                    </div>
                  );
                })}
                {rules.length === 0 && (
                  <div className="empty-state">
                    <UiIcon name="firewall" size={40} stroke={1.3} />
                    <h3>{q ? "No rules match" : fw.active || fw.backend !== "ufw" ? "No rules yet" : "Rules appear once the firewall is on"}</h3>
                    {!q && (fw.active || fw.backend !== "ufw") && <p className="muted">{open ? "Add rules to block specific traffic." : "Everything incoming is blocked until you allow it. Add a rule to open a port."}</p>}
                  </div>
                )}
              </div>
            </>
          )}

          {tab === "ports" && (
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Port</th>
                    <th>Service</th>
                    <th>Listening on</th>
                    <th>From the internet</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {ports.map((l) => {
                    const ex = exposure(l, fw);
                    const rule = ex.rule;
                    return (
                      <tr key={`${l.proto}${l.port}`}>
                        <td className="mono">
                          {l.port}/{l.proto}
                        </td>
                        <td>
                          <b>{serviceName(l.port, l.proto) || l.process || "Unknown"}</b>
                          {serviceName(l.port, l.proto) && l.process && <span className="muted"> · {l.process}</span>}
                        </td>
                        <td className="muted">{l.local ? "This server only" : "All networks"}</td>
                        <td>
                          {ex.state === "local" && <span className="pill">Not reachable</span>}
                          {ex.state === "off" && <span className="pill bad">Exposed (firewall off)</span>}
                          {ex.state === "open" && <span className="pill warn">Open</span>}
                          {ex.state === "limited" && <span className="pill ok">Limited to {ex.rule?.from}</span>}
                          {ex.state === "blocked" && <span className="pill ok">Blocked</span>}
                        </td>
                        <td className="actions">
                          {ex.state === "blocked" && (
                            <button className="btn sm" disabled={busy} onClick={() => allowPort(l)}>
                              Allow
                            </button>
                          )}
                          {(ex.state === "open" || ex.state === "limited") && (rule ? (
                            <button className="btn sm danger" disabled={busy} onClick={() => removeRule(rule)} title="Removes the rule that allows it">
                              Close
                            </button>
                          ) : (
                            <button className="btn sm danger" disabled={busy} onClick={() => blockPort(l)}>
                              Block
                            </button>
                          ))}
                        </td>
                      </tr>
                    );
                  })}
                  {ports.length === 0 && (
                    <tr>
                      <td colSpan={5} className="empty">
                        Nothing is listening.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          )}

          {tab === "banned" && (
            <div className="cron-list">
              {fw.jails.map((j) => (
                <div key={j.name} className="fw-jail">
                  <div className="cron-when">
                    {j.name} <span className="cron-note">· {j.banned.length} banned</span>
                  </div>
                  <div className="fw-ips">
                    {j.banned.map((ip) => (
                      <span key={ip} className="fw-ip">
                        <code>{ip}</code>
                        <button title="Unban" disabled={busy} onClick={() => act(() => api.fail2banUnban(id, j.name, ip), `Unbanned ${ip}`)}>
                          <UiIcon name="close" size={10} />
                        </button>
                      </span>
                    ))}
                    {j.banned.length === 0 && <span className="muted small">No one is banned right now.</span>}
                  </div>
                </div>
              ))}
              {fw.jails.length === 0 && (
                <div className="empty-state">
                  <h3>No active jails</h3>
                  <p className="muted">Fail2ban is installed but no jail is running. Start the fail2ban service from Services.</p>
                </div>
              )}
            </div>
          )}
        </>
      )}

      {adding && (
        <RuleForm
          fw={fw}
          sshPorts={sshPorts}
          initial={adding.editing ? { ...adding, editing: undefined } : adding}
          editing={!!adding.editing}
          onClose={() => setAdding(null)}
          onSave={(r) => {
            const old = adding.editing;
            setAdding(null);
            if (!old) return addRule(r);
            // Changing an SSH rule so it no longer allows SSH would cut this connection.
            const keeps = touchesSsh({ ...r, label: "" }, sshPorts) || (r.port === "" && r.from === "" && r.action === "allow");
            if (fw.active && touchesSsh(old, sshPorts) && !keeps) return setConfirm({ kind: "ssh-edit", old, next: r });
            editRule(old, r);
          }}
        />
      )}

      {confirm && (
        <Modal
          title={confirm.kind === "off" ? "Turn the firewall off?" : confirm.kind === "open-all" ? "Allow all incoming traffic?" : confirm.kind === "ssh-edit" ? "This change would block SSH" : "This rule keeps you connected"}
          onClose={() => setConfirm(null)}
          footer={
            <>
              <button className="btn" onClick={() => setConfirm(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={() => {
                  const c = confirm;
                  setConfirm(null);
                  if (c.kind === "off") act(() => api.fwEnable(id, fw.backend, fw.zone, false, sshPort), "Firewall is off");
                  else if (c.kind === "open-all") act(() => api.fwDefault(id, "incoming", "allow", sshPort), "Default updated");
                  else if (c.kind === "ssh-edit") editRule(c.old, c.next);
                  else doRemove(c.rule);
                }}
              >
                {confirm.kind === "off" ? "Turn off" : confirm.kind === "open-all" ? "Allow everything" : confirm.kind === "ssh-edit" ? "Change anyway" : "Remove anyway"}
              </button>
            </>
          }
        >
          <p className="muted">
            {confirm.kind === "off" && "Every service on this server will be reachable from the internet until you turn it back on. Your rules are kept."}
            {confirm.kind === "open-all" && "Every port that has a service listening will be reachable unless a rule blocks it."}
            {confirm.kind === "ssh-edit" && "This rule currently allows SSH, and the edited version no longer does. With incoming traffic denied by default you would be disconnected and might not get back in."}
            {confirm.kind === "ssh" && `This rule allows SSH (port ${sshPorts.join(", ")}). With the firewall on and incoming traffic denied by default, removing it will disconnect you and you may not be able to get back in.`}
          </p>
        </Modal>
      )}
    </div>
  );
}
