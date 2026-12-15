import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText } from "../api.ts";
import { UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { useVault } from "../components/Vault.tsx";
import { ago } from "../lib/format.ts";
import { renewal, renewalLabel } from "../lib/gitExpiry.ts";
import { BROAD_WARNING } from "../lib/gitPush.ts";
import type { GitAccount, RepoItem, SignInInfo } from "../types/git.ts";
import GitHubConnect from "./sites/GitHubConnect.tsx";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** What EdgePane can read with one account: not asked yet, locked, or the repositories it found. */
type Access = { s: "busy" } | { s: "locked" } | { s: "error"; text: string } | { s: "ok"; repos: RepoItem[] };

type Dialog = { kind: "connect" } | { kind: "renew"; a: GitAccount } | { kind: "repos"; a: GitAccount } | { kind: "disconnect"; a: GitAccount } | null;

/** Every outside account EdgePane is signed in to, as a list: what each can read, which websites hold a copy, and how to remove it. */
export default function Connections() {
  const toast = useToast();
  const { require } = useVault();
  const [list, setList] = useState<GitAccount[] | null>(null);
  const [info, setInfo] = useState<SignInInfo | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [busy, setBusy] = useState("");
  const [access, setAccess] = useState<Record<string, Access>>({});
  const checked = useRef(new Set<string>());

  const load = useCallback(async () => {
    try {
      setList(await api.gitAccounts());
    } catch (e) {
      toast(errText(e), "error");
      setList([]);
    }
  }, [toast]);

  useEffect(() => {
    void api.gitSigninInfo().then(setInfo).catch(() => {});
    // finish removing copies of accounts that were disconnected while a server was away
    void api.gitSyncPending().catch(() => {}).finally(() => void load());
  }, [load]);

  /** Ask GitHub what the account can read. `prompt` lets this ask for the vault password. */
  const check = useCallback(
    async (a: GitAccount, prompt: boolean) => {
      setAccess((m) => ({ ...m, [a.id]: { s: "busy" } }));
      try {
        let repos: RepoItem[];
        try {
          repos = await api.gitRepos(a.id);
        } catch (e) {
          if (errText(e) !== "VAULT_LOCKED") throw e;
          if (!prompt || !(await require())) {
            setAccess((m) => ({ ...m, [a.id]: { s: "locked" } }));
            return;
          }
          repos = await api.gitRepos(a.id);
        }
        setAccess((m) => ({ ...m, [a.id]: { s: "ok", repos } }));
      } catch (e) {
        setAccess((m) => ({ ...m, [a.id]: { s: "error", text: errText(e) } }));
      }
    },
    [require],
  );

  // look at each account once, without asking for the vault password
  useEffect(() => {
    for (const a of list ?? []) {
      if (a.disconnected || checked.current.has(a.id)) continue;
      checked.current.add(a.id);
      void check(a, false);
    }
  }, [list, check]);

  // coming back from GitHub after choosing repositories looks again
  useEffect(() => {
    const back = () => {
      for (const a of list ?? []) {
        const x = access[a.id];
        if (!a.disconnected && x?.s === "ok" && x.repos.length === 0) void check(a, false);
      }
    };
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [list, access, check]);

  const refreshAll = () => {
    checked.current.clear();
    void load();
  };

  const updateOnServers = async (a: GitAccount) => {
    setBusy(a.id);
    try {
      if (a.broad && !window.confirm(BROAD_WARNING)) return;
      const t = await api.gitTokenRefresh(a.id, a.broad);
      toast(t.offline ? `Updated ${plural(t.done, "website")}. ${plural(t.offline, "website")} could not be reached; connect to those servers and try again.` : `Updated ${plural(t.done, "website")}.`);
    } catch (e) {
      toast(`The token does not work, so no website was changed: ${errText(e)}. Connect the account again.`, "error");
    } finally {
      setBusy("");
    }
  };

  const disconnect = async (a: GitAccount) => {
    setBusy(a.id);
    setDialog(null);
    try {
      const t = await api.gitDisconnect(a.id);
      toast(t.offline ? `Disconnected ${a.login}. ${plural(t.offline, "website")} could not be reached, so their copy is removed when you connect to them.` : `Disconnected ${a.login}.`);
      if (t.note) toast(t.note);
      checked.current.delete(a.id);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
      void load();
    }
  };

  const go = (url: string) => void api.gitOpen(url).catch((e) => toast(errText(e), "error"));

  const accounts = (list ?? []).filter((a) => !a.disconnected);
  const waiting = (list ?? []).filter((a) => a.disconnected);

  return (
    <div className="obs-scroll">
      <div className="cn">
        <div className="cn-head">
          <p className="dp-lead grow">
            Accounts belong to you, not to one server, so every server you connect to can use them. A connected account only reads code. Its token stays in your encrypted vault on this computer, and a copy is stored on a server only for a website you set up there.
          </p>
          <button className="btn primary" onClick={() => setDialog({ kind: "connect" })}>
            <UiIcon name="plus" size={13} stroke={2.2} /> Connect GitHub…
          </button>
          <button className="btn ghost" onClick={refreshAll} title="Check again" aria-label="Refresh">
            <UiIcon name="refresh" size={13} />
          </button>
        </div>

        {list === null && <p className="hint">Loading…</p>}

        {list && accounts.length === 0 && (
          <div className="cn-empty">
            <UiIcon name="git" size={28} />
            <h3>No accounts connected</h3>
            <p className="muted">Connect GitHub to pick repositories from a list and let your servers fetch private code.</p>
            <button className="btn primary" onClick={() => setDialog({ kind: "connect" })}>
              Connect GitHub…
            </button>
          </div>
        )}

        {accounts.length > 0 && (
          <div className="table-wrap cn-table">
            <table className="table">
              <thead>
                <tr>
                  <th>Account</th>
                  <th>Repositories</th>
                  <th>Used by</th>
                  <th>Connected</th>
                  <th aria-label="Actions" />
                </tr>
              </thead>
              <tbody>
                {accounts.map((a) => {
                  const x = access[a.id];
                  const servers = new Set(a.holders.map((h) => h.server)).size;
                  const none = x?.s === "ok" && x.repos.length === 0;
                  const due = renewal(a);
                  const warning = renewalLabel(due);
                  return (
                    <tr key={a.id}>
                      <td>
                        <div className="cn-name">
                          <UiIcon name="git" size={15} />
                          <div>
                            <b>{a.login}</b>
                            <div className="muted small">
                              GitHub · {a.kind === "app" ? "signed in" : "token"}
                              {a.name ? ` · ${a.name}` : ""}
                            </div>
                          </div>
                        </div>
                        {(a.expiring || a.broad) && (
                          <div className="cn-flags">
                            {a.expiring && !warning && <span className="pill warn" title="The copies on servers stop working with it, and automatic deploys stop.">Sign-in expires</span>}
                            {warning && <span className="pill warn" title="After that date this account stops working, and so do the copies on servers and automatic deploys. Sign in again before then.">{warning}</span>}
                            {a.broad && <span className="pill warn" title="A classic token can change every repository you own, not only read them. A fine-grained read-only token is safer.">Classic token</span>}
                          </div>
                        )}
                      </td>
                      <td>
                        {!x || x.s === "busy" ? (
                          <span className="muted">Checking…</span>
                        ) : x.s === "ok" ? (
                          none ? (
                            <span className="pill warn">Nothing shared yet</span>
                          ) : (
                            plural(x.repos.length, "repository", "repositories")
                          )
                        ) : x.s === "locked" ? (
                          <span className="muted">Vault locked</span>
                        ) : (
                          <span className="dp-bad" title={x.text}>
                            Could not check
                          </span>
                        )}
                      </td>
                      <td>{a.holders.length ? `${plural(a.holders.length, "website")} on ${plural(servers, "server")}` : <span className="muted">None</span>}</td>
                      <td className="muted">{a.addedAt ? ago(a.addedAt) : ""}</td>
                      <td className="cn-actions">
                        <button className="btn sm" onClick={() => setDialog({ kind: "repos", a })}>
                          Repositories…
                        </button>
                        {(due.state === "soon" || due.state === "past") && (
                          <button className="btn sm primary" disabled={busy === a.id} onClick={() => setDialog({ kind: "renew", a })}>
                            Sign in again
                          </button>
                        )}
                        {a.holders.length > 0 && (
                          <button className="btn sm" disabled={busy === a.id} onClick={() => void updateOnServers(a)} title="Send the current token to every server that has a copy">
                            Update on servers
                          </button>
                        )}
                        <button className="btn sm" disabled={busy === a.id} onClick={() => setDialog({ kind: "disconnect", a })}>
                          Disconnect…
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}

        {waiting.length > 0 && (
          <p className="small muted" role="status">
            Still to remove: {waiting.map((a) => `${a.login} (${plural(a.holders.length, "website")})`).join(", ")}. This happens when you connect to those servers.
          </p>
        )}
      </div>

      {dialog?.kind === "connect" && (
        <Modal title="Connect GitHub" onClose={() => setDialog(null)} footer={<button className="btn" onClick={() => setDialog(null)}>Cancel</button>}>
          <GitHubConnect
            onConnected={(a) => {
              // straight on to the repositories it can read, with no extra step
              toast(`Connected ${a.login}.`);
              checked.current.add(a.id);
              void check(a, false);
              setDialog({ kind: "repos", a });
              void load();
            }}
          />
        </Modal>
      )}

      {dialog?.kind === "renew" && (
        <Modal title={`Sign in again · ${dialog.a.login}`} onClose={() => setDialog(null)} footer={<button className="btn" onClick={() => setDialog(null)}>Cancel</button>}>
          <GitHubConnect
            renew={dialog.a}
            onConnected={(a, t) => {
              toast(t ? `Signed in again. ${t.offline ? `Updated ${plural(t.done, "website")}; ${plural(t.offline, "website")} could not be reached, so use Update on servers once you are connected to them.` : `Updated ${plural(t.done, "website")}.`}` : `Signed in again as ${a.login}.`);
              checked.current.delete(a.id);
              setDialog(null);
              refreshAll();
            }}
          />
        </Modal>
      )}

      {dialog?.kind === "repos" && (
        <Repos a={dialog.a} x={access[dialog.a.id]} installUrl={info?.installUrl ?? ""} check={check} go={go} onClose={() => setDialog(null)} />
      )}

      {dialog?.kind === "disconnect" && <Disconnect a={dialog.a} onClose={() => setDialog(null)} onConfirm={() => void disconnect(dialog.a)} />}
    </div>
  );
}

/** The repositories one account can read, with a way to share more. */
function Repos({ a, x, installUrl, check, go, onClose }: { a: GitAccount; x: Access | undefined; installUrl: string; check: (a: GitAccount, prompt: boolean) => Promise<void>; go: (url: string) => void; onClose: () => void }) {
  const [q, setQ] = useState("");
  useEffect(() => {
    if (!x || x.s === "locked" || x.s === "error") void check(a, true);
    // asked once when it opens
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const repos = x?.s === "ok" ? x.repos : [];
  const shown = repos.filter((r) => r.fullName.toLowerCase().includes(q.trim().toLowerCase()));
  return (
    <Modal
      title={`Repositories · ${a.login}`}
      onClose={onClose}
      footer={
        <>
          {a.kind === "app" && installUrl && (
            <button className="btn" onClick={() => go(installUrl)}>
              Choose repositories on GitHub
            </button>
          )}
          {a.kind === "token" && (
            <button className="btn" onClick={() => go("https://github.com/settings/personal-access-tokens")}>
              Edit the token
            </button>
          )}
          <button className="btn" disabled={x?.s === "busy"} onClick={() => void check(a, true)}>
            Check again
          </button>
          <span className="grow" />
          <button className="btn primary" onClick={onClose}>
            Done
          </button>
        </>
      }
    >
      <p className="muted small">
        {a.kind === "app" ? "GitHub shares only the repositories you choose when you install EdgePane." : "These are the repositories this token can read."} EdgePane reads them; it never changes them.
      </p>
      <input className="dp-search" type="search" placeholder="Search repositories" aria-label="Search repositories" value={q} onChange={(e) => setQ(e.target.value)} />
      <ul className="dp-repos cn-repos" aria-label="Repositories">
        {(!x || x.s === "busy") && <li className="hint dp-empty">Loading…</li>}
        {x?.s === "locked" && <li className="hint dp-empty">The vault is locked. Press Check again to unlock it.</li>}
        {x?.s === "error" && <li className="hint dp-empty dp-bad">{x.text}</li>}
        {x?.s === "ok" && repos.length === 0 && <li className="hint dp-empty">{a.kind === "app" ? "Nothing is shared yet. Choose repositories on GitHub, then come back and check again." : "This token can not read any repository. Give it access on GitHub, then check again."}</li>}
        {x?.s === "ok" && repos.length > 0 && shown.length === 0 && <li className="hint dp-empty">No repository matches.</li>}
        {shown.map((r) => (
          <li key={r.fullName}>
            <div className="dp-repo">
              <span className="dp-repo-name">{r.fullName}</span>
              {r.private && <span className="pill">Private</span>}
              {r.description && <span className="dp-repo-desc muted small">{r.description}</span>}
            </div>
          </li>
        ))}
      </ul>
      {x?.s === "ok" && repos.length > 0 && <p className="small muted">{plural(repos.length, "repository", "repositories")}</p>}
    </Modal>
  );
}

/** Asks for the account's name before removing it: it takes the token off this computer and every server that has a copy. */
function Disconnect({ a, onClose, onConfirm }: { a: GitAccount; onClose: () => void; onConfirm: () => void }) {
  const [typed, setTyped] = useState("");
  const ok = typed.trim().toLowerCase() === a.login.toLowerCase();
  return (
    <Modal
      title={`Disconnect ${a.login}?`}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            Keep it
          </button>
          <button type="button" className="btn danger" disabled={!ok} onClick={onConfirm}>
            Disconnect
          </button>
        </>
      }
    >
      <p>This deletes the token on this computer{a.holders.length ? " and removes its copy from these websites" : ""}.</p>
      {a.holders.length > 0 && (
        <ul className="cn-affected">
          {a.holders.map((h) => (
            <li key={`${h.server}/${h.site}`}>
              <b>{h.site}</b>
            </li>
          ))}
        </ul>
      )}
      <p className="muted">Websites already deployed keep running, but cannot fetch private code until you connect again. To revoke the access at GitHub as well, remove EdgePane in your GitHub settings.</p>
      <label className="field">
        <span>
          Type <b className="mono">{a.login}</b> to confirm
        </span>
        <input className="mono" value={typed} autoFocus autoComplete="off" spellCheck={false} onChange={(e) => setTyped(e.target.value)} onKeyDown={(e) => e.key === "Enter" && ok && onConfirm()} />
      </label>
    </Modal>
  );
}
