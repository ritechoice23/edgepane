import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import type { ToastFn } from "../../components/Toast.tsx";
import { ago } from "../../lib/format.ts";
import type { GitAccount, SignInInfo } from "../../types/git.ts";
import GitHubConnect from "./GitHubConnect.tsx";

const sites = (n: number) => `${n} ${n === 1 ? "site" : "sites"}`;

/** The connected GitHub accounts: what each can read, where its token has been copied, and how to remove it. */
export default function Accounts({ toast, onClose }: { toast: ToastFn; onClose: () => void }) {
  const [list, setList] = useState<GitAccount[] | null>(null);
  const [info, setInfo] = useState<SignInInfo | null>(null);
  const [adding, setAdding] = useState(false);
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState("");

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

  const refresh = async (a: GitAccount) => {
    setBusy(a.id);
    try {
      const t = await api.gitTokenRefresh(a.id);
      toast(t.offline ? `Updated ${sites(t.done)}. ${sites(t.offline)} could not be reached; connect to those servers and try again.` : `Updated ${sites(t.done)}.`);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };
  const disconnect = async (a: GitAccount) => {
    setBusy(a.id);
    setConfirm("");
    try {
      const t = await api.gitDisconnect(a.id);
      toast(t.offline ? `Disconnected ${a.login}. ${sites(t.offline)} could not be reached, so their copy is removed when you connect to them.` : `Disconnected ${a.login}.`);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
      void load();
    }
  };

  const active = (list ?? []).filter((a) => !a.disconnected);
  const waiting = (list ?? []).filter((a) => a.disconnected);

  return (
    <Modal
      title="GitHub accounts"
      onClose={onClose}
      footer={
        <button className="btn primary" onClick={onClose}>
          Done
        </button>
      }
    >
      <p className="dp-lead">
        A connected account lets you pick repositories from a list, and lets your servers fetch private code by themselves. The token only reads repositories. It is kept in your encrypted vault, and a copy is stored on a server only for a site you set up there.
      </p>
      {list === null && <p className="hint">Loading…</p>}
      {list && active.length === 0 && !adding && <p className="hint">No account is connected yet.</p>}

      <ul className="dp-accounts">
        {active.map((a) => (
          <li key={a.id} className="dp-account">
            <div className="dp-account-main">
              <b>{a.login}</b>
              {a.name && <span className="muted"> · {a.name}</span>}
              <div className="muted small">
                {a.kind === "app" ? "Signed in with GitHub" : "A token you pasted"} · {a.holders.length ? `copied to ${sites(a.holders.length)}` : "not copied to any server"}
                {a.addedAt ? ` · connected ${ago(a.addedAt)}` : ""}
              </div>
              {a.expiring && <div className="small dp-warn">This sign-in expires, and the copies on servers stop working with it.</div>}
              {a.broad && <div className="small dp-warn">This is a classic token. It can change every repository you own, not only read them. A fine-grained read-only token is safer.</div>}
            </div>
            <div className="dp-actions">
              {a.kind === "app" && info?.installUrl && (
                <button className="btn sm" onClick={() => void api.gitOpen(info.installUrl).catch(() => {})}>
                  Choose repositories
                </button>
              )}
              {a.holders.length > 0 && (
                <button className="btn sm" disabled={busy === a.id} onClick={() => void refresh(a)}>
                  Update on servers
                </button>
              )}
              {confirm === a.id ? (
                <>
                  <button className="btn sm danger" disabled={busy === a.id} onClick={() => void disconnect(a)}>
                    Disconnect
                  </button>
                  <button className="btn sm ghost" onClick={() => setConfirm("")}>
                    Keep
                  </button>
                </>
              ) : (
                <button className="btn sm" disabled={busy === a.id} onClick={() => setConfirm(a.id)}>
                  Disconnect…
                </button>
              )}
            </div>
            {confirm === a.id && (
              <p className="small muted dp-account-warn">
                This deletes the token here and removes its copy from {a.holders.length ? sites(a.holders.length) : "every server"}. Sites already deployed keep running, but cannot fetch private code until you connect again. To revoke the access at GitHub as well, remove EdgePane from your GitHub settings.
              </p>
            )}
          </li>
        ))}
      </ul>

      {waiting.length > 0 && (
        <p className="small muted" role="status">
          Still to remove: {waiting.map((a) => `${a.login} (${sites(a.holders.length)})`).join(", ")}. This happens when you connect to those servers.
        </p>
      )}

      {adding ? (
        <GitHubConnect
          lead="Connect a GitHub account."
          onConnected={(a) => {
            setAdding(false);
            toast(`Connected ${a.login}.`);
            void load();
          }}
        />
      ) : (
        <button className="btn" onClick={() => setAdding(true)}>
          {active.length ? "Add another account…" : "Connect GitHub…"}
        </button>
      )}
    </Modal>
  );
}
