import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import { JAIL_DEFAULTS, allBanned, allowUnion, isLoopback, shortDuration, fmtDuration } from "./fail2ban.ts";
import { AllowDialog, BanDialog, ConfirmDialog, JailDialog } from "./fail2ban/Dialogs.tsx";
import { Log } from "./fail2ban/Log.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { F2bAction, F2bJail, F2bJailCfg, F2bStatus } from "../types/security.ts";

type Tab = "jails" | "banned" | "allow" | "log";

type Dlg =
  | null
  | { kind: "ban"; jail?: string }
  | { kind: "jail"; name: string }
  | { kind: "allow" }
  | { kind: "unbanAll"; jail: string | null }
  | { kind: "stop" };

export interface Fail2banProps extends Pick<AppViewProps, "session" | "active"> {}

/** The settings of a running jail, as the form that saves it. */
const cfgOf = (j: F2bJail, patch: Partial<F2bJailCfg> = {}): F2bJailCfg => ({
  enabled: true,
  banTime: j.banTime,
  findTime: j.findTime,
  maxRetry: j.maxRetry,
  ignore: j.ignore.filter((ip) => !isLoopback(ip)),
  ...patch,
});

export default function Fail2ban({ session, active }: Fail2banProps) {
  const toast = useToast();
  const id = session.id;
  const [st, setSt] = useState<F2bStatus | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<Tab>("jails");
  const [busy, setBusy] = useState(false);
  const [dlg, setDlg] = useState<Dlg>(null);
  const [q, setQ] = useState("");

  const load = useCallback(async () => {
    try {
      setSt(await api.f2bStatus(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const { job, running: installing, start, dismiss } = useJob((ok) => {
    toast(ok ? "Fail2ban installed" : "That did not finish — see the log", ok ? "info" : "error");
    load();
  });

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

  const banned = useMemo(() => allBanned(st?.jails || []), [st]);
  const bannedNow = useMemo(() => new Set(banned.map((b) => b.ip)), [banned]);
  const allow = useMemo(() => allowUnion(st?.jails || []), [st]);

  if (!st) {
    return (
      <div className="page">
        {error ? <div className="error-box pre">{error}</div> : <div className="empty-state">Checking Fail2ban…</div>}
        {error && (
          <button className="btn" onClick={load}>
            Try again
          </button>
        )}
      </div>
    );
  }

  const jails = st.jails;
  const running = st.running;
  const sshJail = st.available.includes("sshd");
  const sshGuarded = jails.some((j) => j.name === "sshd");
  const idle = st.available.filter((n) => !jails.some((j) => j.name === n));
  const totalBanned = jails.reduce((n, j) => n + j.currentlyBanned, 0);
  const everBanned = jails.reduce((n, j) => n + j.totalBanned, 0);
  const failing = jails.reduce((n, j) => n + j.currentlyFailed, 0);

  const service = (a: F2bAction, ok: string) => act(() => api.f2bService(id, a), ok);
  const install = () => start("Installing Fail2ban", (jid) => api.appInstall(id, jid, st.pm, ["fail2ban"]));

  /** Change the allow list of every running jail (each keeps its own other entries). */
  const applyAllow = async (edit: (cur: string[]) => string[]) => {
    for (const j of jails) {
      const cur = j.ignore.filter((ip) => !isLoopback(ip));
      const next = edit(cur);
      if (next.length !== cur.length || next.some((ip, i) => ip !== cur[i])) await api.f2bJailSave(id, j.name, cfgOf(j, { ignore: next }), true);
    }
  };
  const withIp = (ip: string) => (cur: string[]) => (cur.includes(ip) ? cur : [...cur, ip]);
  const editAllow = (edit: (cur: string[]) => string[], ok: string) => act(() => applyAllow(edit), ok);
  const addAllow = (ip: string) => editAllow(withIp(ip), `${ip} will never be banned`);
  const removeAllow = (ip: string) => editAllow((cur) => cur.filter((x) => x !== ip), `${ip} can be banned again`);

  const protectSsh = () =>
    act(() => api.f2bJailSave(id, "sshd", { enabled: true, ...JAIL_DEFAULTS, ignore: st.myIp ? [st.myIp] : [] }, false), "SSH is now protected");

  const tone = !st.installed ? "bad" : !running ? "bad" : !sshGuarded ? "warn" : "ok";
  const title = !st.installed ? "Fail2ban is not installed" : !running ? "Fail2ban is stopped" : !sshGuarded && sshJail ? "Fail2ban is running, but SSH is not protected" : jails.length === 0 ? "Fail2ban is running with no jails" : "Fail2ban is guarding this server";
  const sub = !st.installed
    ? "Without it, anyone can keep guessing passwords on this server's sign-in and web logins."
    : !running
      ? "Nothing is being banned. Start it to block addresses that keep failing to sign in."
      : `${jails.length} jail${jails.length === 1 ? "" : "s"} · ${totalBanned} banned now${st.version ? ` · version ${st.version}` : ""}`;

  const rows = banned.filter((b) => !q || `${b.ip} ${b.jail}`.toLowerCase().includes(q.toLowerCase()));

  return (
    <div className="page fw">
      <div className="upd-hero">
        <div className={`upd-badge ${tone}`}>
          <UiIcon name="shield" size={28} stroke={1.5} />
        </div>
        <div className="grow">
          <h2>{title}</h2>
          <div className="muted">{sub}</div>
        </div>
        {!st.installed ? (
          st.pm && (
            <button className="btn primary" disabled={installing} onClick={install}>
              Install Fail2ban
            </button>
          )
        ) : (
          <div className="head-actions">
            {running && (
              <>
                <button className="btn" disabled={busy} onClick={() => service("reload", "Settings reloaded")} title="Re-read the settings without stopping">
                  Reload
                </button>
                <button className="btn" disabled={busy} onClick={() => service("restart", "Fail2ban restarted")}>
                  Restart
                </button>
              </>
            )}
            <label className="switch-row" title={running ? "Stop Fail2ban" : "Start Fail2ban"}>
              <span className="muted">{running ? "On" : "Off"}</span>
              <button className={`switch ${running ? "on" : ""}`} disabled={busy} onClick={() => (running ? setDlg({ kind: "stop" }) : service("start", "Fail2ban started"))} aria-label="Fail2ban">
                <i />
              </button>
            </label>
          </div>
        )}
      </div>

      {error && <div className="error-box pre">{error}</div>}
      <JobPanel job={job} onDismiss={dismiss} />
      {!st.installed && !st.pm && <div className="warn-box">No supported package manager was found, so Fail2ban cannot be installed from here.</div>}

      {st.installed && (
        <>
          {running && !sshGuarded && sshJail && (
            <div className="warn-box row">
              <span>SSH sign-ins are not being watched. Turn on the sshd jail so repeated wrong passwords get banned{st.myIp ? ` (your address, ${st.myIp}, is added to the allow list so you cannot lock yourself out)` : ""}.</span>
              <button className="btn primary" disabled={busy} onClick={protectSsh}>
                Protect SSH
              </button>
            </div>
          )}
          {!running && <div className="warn-box">Fail2ban is installed but not running{st.boot ? "" : " and will not start when the server boots"}.</div>}

          {running && (
            <div className="fw-defaults">
              <div className="stat-row">
                <div>
                  <small>Banned now</small>
                  <b>{totalBanned}</b>
                </div>
                <div>
                  <small>Banned in total</small>
                  <b>{everBanned}</b>
                </div>
                <div>
                  <small>Failing right now</small>
                  <b>{failing}</b>
                </div>
                <div>
                  <small>Jails</small>
                  <b>{jails.length}</b>
                </div>
              </div>
              <span className="grow" />
              <label className="check" title="Start Fail2ban whenever the server boots">
                <input type="checkbox" checked={st.boot} disabled={busy} onChange={(e) => service(e.target.checked ? "enable" : "disable", e.target.checked ? "Fail2ban will start at boot" : "Fail2ban will not start at boot")} />
                Start at boot
              </label>
            </div>
          )}

          <div className="cron-bar">
            <div className="seg">
              <button className={tab === "jails" ? "on" : ""} onClick={() => setTab("jails")}>
                Jails
              </button>
              <button className={tab === "banned" ? "on" : ""} onClick={() => setTab("banned")}>
                Banned{banned.length ? ` (${banned.length})` : ""}
              </button>
              <button className={tab === "allow" ? "on" : ""} onClick={() => setTab("allow")}>
                Allow list{allow.length ? ` (${allow.length})` : ""}
              </button>
              <button className={tab === "log" ? "on" : ""} onClick={() => setTab("log")}>
                Activity
              </button>
            </div>
            <div className="head-actions">
              {tab === "banned" && <input className="search" placeholder="Filter…" value={q} onChange={(e) => setQ(e.target.value)} />}
              <button className="btn" onClick={load} disabled={busy} title="Refresh">
                <UiIcon name="refresh" size={14} />
              </button>
              {running && jails.length > 0 && (tab === "jails" || tab === "banned") && (
                <button className="btn primary" onClick={() => setDlg({ kind: "ban" })}>
                  <UiIcon name="plus" size={13} stroke={2.2} /> Ban an IP
                </button>
              )}
              {running && jails.length > 0 && tab === "allow" && (
                <button className="btn primary" onClick={() => setDlg({ kind: "allow" })}>
                  <UiIcon name="plus" size={13} stroke={2.2} /> Add address
                </button>
              )}
            </div>
          </div>

          {tab === "jails" && (
            <div className="cron-list">
              {jails.map((j) => (
                <div key={j.name} className="fw-jail">
                  <div className="cron-row" style={{ padding: 0, background: "none", border: 0 }}>
                    <div className="cron-main">
                      <div className="cron-when">
                        {j.name} <span className="cron-note">· {j.currentlyBanned} banned now · {j.totalBanned} in total · {j.totalFailed} failed attempts</span>
                      </div>
                      <div className="cron-cmd">
                        Bans for {fmtDuration(j.banTime)} after {j.maxRetry} failed {j.maxRetry === 1 ? "attempt" : "attempts"} within {fmtDuration(j.findTime)}
                        {j.source ? ` · watching ${j.source}` : ""}
                      </div>
                    </div>
                    <button className="btn sm" disabled={busy} onClick={() => setDlg({ kind: "ban", jail: j.name })}>
                      Ban an IP
                    </button>
                    <button className="tbtn" title="Settings" disabled={busy} onClick={() => setDlg({ kind: "jail", name: j.name })}>
                      <UiIcon name="edit" size={15} />
                    </button>
                    <button className={`switch on`} title={`Turn ${j.name} off`} disabled={busy} onClick={() => act(() => api.f2bJailSave(id, j.name, cfgOf(j, { enabled: false }), true), `${j.name} is off`)} aria-label={`Turn ${j.name} off`}>
                      <i />
                    </button>
                  </div>
                  {j.banned.length > 0 && (
                    <div className="fw-ips">
                      {j.banned.map((ip) => (
                        <span key={ip} className="fw-ip">
                          <code>{ip}</code>
                          <button title="Unban" disabled={busy} onClick={() => act(() => api.fail2banUnban(id, j.name, ip), `Unbanned ${ip}`)}>
                            <UiIcon name="close" size={10} />
                          </button>
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              ))}
              {running && jails.length === 0 && (
                <div className="empty-state">
                  <h3>No jails are running</h3>
                  <p className="muted">A jail watches one service's log and bans addresses that keep failing. Turn one on below.</p>
                </div>
              )}
              {running && idle.length > 0 && (
                <>
                  <div className="muted small" style={{ marginTop: 10 }}>
                    Available jails that are off
                  </div>
                  {idle.map((n) => (
                    <div key={n} className="cron-row off">
                      <div className="cron-main">
                        <div className="cron-when">{n}</div>
                      </div>
                      <button className="btn sm" disabled={busy} onClick={() => setDlg({ kind: "jail", name: n })}>
                        Turn on…
                      </button>
                    </div>
                  ))}
                </>
              )}
            </div>
          )}

          {tab === "banned" && (
            <>
              <div className="table-wrap">
                <table className="table">
                  <thead>
                    <tr>
                      <th>Address</th>
                      <th>Jail</th>
                      <th />
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((b) => (
                      <tr key={`${b.jail}|${b.ip}`}>
                        <td className="mono">{b.ip}</td>
                        <td className="muted">{b.jail}</td>
                        <td className="actions">
                          <button className="btn sm" disabled={busy} onClick={() => act(() => api.fail2banUnban(id, b.jail, b.ip), `Unbanned ${b.ip}`)}>
                            Unban
                          </button>
                          <button
                            className="btn sm"
                            disabled={busy}
                            title="Unban it and never ban it again"
                            onClick={() =>
                              act(async () => {
                                await api.fail2banUnban(id, b.jail, b.ip);
                                await applyAllow(withIp(b.ip));
                              }, `${b.ip} is unbanned and will never be banned`)
                            }
                          >
                            Unban and allow
                          </button>
                        </td>
                      </tr>
                    ))}
                    {rows.length === 0 && (
                      <tr>
                        <td colSpan={3} className="empty">
                          {q ? "Nothing matches." : running ? "No one is banned right now." : "Start Fail2ban to see who is banned."}
                        </td>
                      </tr>
                    )}
                  </tbody>
                </table>
              </div>
              {banned.length > 0 && (
                <div style={{ marginTop: 10 }}>
                  <button className="btn danger" disabled={busy} onClick={() => setDlg({ kind: "unbanAll", jail: null })}>
                    Unban everyone
                  </button>
                </div>
              )}
            </>
          )}

          {tab === "allow" && (
            <div className="cron-list">
              <div className="cron-row">
                <div className="cron-main">
                  <div className="cron-when">
                    This server itself <span className="cron-note">· 127.0.0.0/8, ::1</span>
                  </div>
                  <div className="cron-cmd">Always allowed, so local services are never banned.</div>
                </div>
                <span className="pill">built in</span>
              </div>
              {allow.map((a) => (
                <div key={a.ip} className="cron-row">
                  <div className="cron-main">
                    <div className="cron-when mono">
                      {a.ip} {a.ip === st.myIp && <span className="cron-note">· this is you</span>}
                    </div>
                    {a.inJails < jails.length && <div className="cron-cmd">Only in {a.inJails} of {jails.length} jails</div>}
                  </div>
                  <button className="tbtn danger" title="Remove from the allow list" disabled={busy} onClick={() => removeAllow(a.ip)}>
                    <UiIcon name="trash" size={15} />
                  </button>
                </div>
              ))}
              {st.myIp && !allow.some((a) => a.ip === st.myIp) && !isLoopback(st.myIp) && jails.length > 0 && (
                <div className="warn-box row">
                  <span>Your address ({st.myIp}) is not on the allow list. If you mistype your password too often, you could be banned from your own server.</span>
                  <button className="btn" disabled={busy} onClick={() => addAllow(st.myIp)}>
                    Allow my address
                  </button>
                </div>
              )}
              {jails.length === 0 && <div className="empty-state"><p className="muted">Turn on a jail first; the allow list applies to running jails.</p></div>}
            </div>
          )}

          {tab === "log" && <Log serverId={id} active={active && tab === "log"} bannedNow={bannedNow} />}
        </>
      )}

      {dlg?.kind === "ban" && (
        <BanDialog
          jails={jails}
          jail={dlg.jail}
          myIp={st.myIp}
          onClose={() => setDlg(null)}
          onBan={(jail, ip) => {
            setDlg(null);
            act(() => api.f2bBan(id, jail, ip), `Banned ${ip}`);
          }}
        />
      )}
      {dlg?.kind === "allow" && (
        <AllowDialog
          myIp={st.myIp}
          onClose={() => setDlg(null)}
          onAdd={(ip) => {
            setDlg(null);
            addAllow(ip);
          }}
        />
      )}
      {dlg?.kind === "jail" && (
        <JailDialog
          key={dlg.name}
          name={dlg.name}
          jail={jails.find((j) => j.name === dlg.name)}
          ignore={(jails.find((j) => j.name === dlg.name)?.ignore ?? (st.myIp ? [st.myIp] : [])).filter((ip) => !isLoopback(ip))}
          onClose={() => setDlg(null)}
          onSave={(cfg) => {
            const name = dlg.name;
            const live = jails.some((j) => j.name === name);
            setDlg(null);
            act(() => api.f2bJailSave(id, name, cfg, live), live ? `${name} updated (${shortDuration(cfg.banTime)} ban)` : `${name} is on`);
          }}
        />
      )}
      {dlg?.kind === "unbanAll" && (
        <ConfirmDialog
          title="Unban everyone?"
          confirm="Unban everyone"
          danger
          onClose={() => setDlg(null)}
          onConfirm={() => {
            const j = dlg.jail;
            setDlg(null);
            act(() => api.f2bUnbanAll(id, j), "Everyone is unbanned");
          }}
        >
          Every address Fail2ban is blocking right now will be let back in. Any that keep failing will be banned again.
        </ConfirmDialog>
      )}
      {dlg?.kind === "stop" && (
        <ConfirmDialog
          title="Stop Fail2ban?"
          confirm="Stop"
          danger
          onClose={() => setDlg(null)}
          onConfirm={() => {
            setDlg(null);
            service("stop", "Fail2ban stopped");
          }}
        >
          Nothing will be banned while it is stopped, and addresses that are banned now are let back in.
        </ConfirmDialog>
      )}
    </div>
  );
}
