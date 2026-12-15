import { useEffect, useRef, useState } from "react";
import { api, errText } from "../../api.ts";
import { useVault } from "../../components/Vault.tsx";
import { BROAD_WARNING } from "../../lib/gitPush.ts";
import type { DeviceStart, GitAccount, SignInInfo, Tally } from "../../types/git.ts";

interface Props {
  /** `pushed` is how many websites got the new token, when this was a renewal */
  onConnected: (a: GitAccount, pushed?: Tally) => void;
  /** shown above the buttons */
  lead?: string;
  /** sign in again to this account: its token is replaced and sent to the websites that held the old one */
  renew?: GitAccount;
}

/** How long to wait for someone to choose repositories on GitHub before offering to carry on without. */
const INSTALL_WAIT_MS = 15 * 60 * 1000;

/** Connect a GitHub account: the sign-in code flow, or a pasted token. The token is kept in the vault and never shown.
 *  After a sign-in with nothing shared yet, it opens GitHub's page for choosing repositories and carries on by itself
 *  once some are chosen, so `onConnected` fires when the person can actually pick a repository. */
export default function GitHubConnect({ onConnected, lead, renew }: Props) {
  const { require } = useVault();
  const [info, setInfo] = useState<SignInInfo | null>(null);
  const [mode, setMode] = useState<"start" | "code" | "token" | "install">(renew?.kind === "token" ? "token" : "start");
  const [acct, setAcct] = useState<GitAccount | null>(null);
  const [dev, setDev] = useState<DeviceStart | null>(null);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const live = useRef(true);
  const run = useRef(0);

  useEffect(() => {
    live.current = true;
    api.gitSigninInfo().then((i) => live.current && setInfo(i)).catch(() => live.current && setInfo({ available: false, installUrl: "" }));
    return () => {
      live.current = false;
      run.current++;
    };
  }, []);

  const start = async () => {
    setErr("");
    setBusy(true);
    try {
      if (!(await require())) return;
      const d = await api.gitDeviceStart();
      setDev(d);
      setMode("code");
      void api.gitOpen(d.verificationUri).catch(() => {});
      const mine = ++run.current;
      let wait = d.interval;
      const stop = Date.now() + d.expiresIn * 1000;
      while (live.current && run.current === mine && Date.now() < stop) {
        await new Promise((r) => setTimeout(r, wait * 1000));
        if (!live.current || run.current !== mine) return;
        const p = await api.gitDevicePoll(d.deviceCode);
        if (p.status === "done" && p.account) return void (await finish(p.account));
        if (p.status === "slow") wait = Math.max(wait + 5, p.interval);
        if (p.status === "denied") return fail("The sign-in was cancelled on GitHub.");
        if (p.status === "expired") return fail("The code ran out of time. Start again.");
        if (p.status === "failed") return fail(p.message || "GitHub refused the sign-in.");
      }
      if (live.current && run.current === mine) fail("The code ran out of time. Start again.");
    } catch (e) {
      fail(errText(e));
    } finally {
      if (live.current) setBusy(false);
    }
  };
  /** A fresh sign-in has no repositories until the app is installed on some: send them to choose, and wait. */
  const finish = async (a: GitAccount) => {
    if (renew) return renewed(a);
    const mine = ++run.current;
    let url = info?.installUrl ?? "";
    if (!url) url = await api.gitSigninInfo().then((i) => i.installUrl).catch(() => "");
    let shared = true;
    try {
      shared = a.kind !== "app" || !url || (await api.gitRepos(a.id)).length > 0;
    } catch {
      shared = true; // can't tell: hand over, where the picker shows what went wrong
    }
    if (shared) return onConnected(a);
    if (!live.current || run.current !== mine) return;
    setAcct(a);
    setMode("install");
    void api.gitOpen(url).catch(() => {});
    const stop = Date.now() + INSTALL_WAIT_MS;
    while (live.current && run.current === mine && Date.now() < stop) {
      await new Promise((r) => setTimeout(r, 3000));
      if (!live.current || run.current !== mine) return;
      try {
        if ((await api.gitRepos(a.id)).length > 0) return onConnected(a);
      } catch {
        /* try again */
      }
    }
  };
  /** The new token replaces the old one under the same account, then goes to every website that held the old one. */
  const renewed = async (a: GitAccount) => {
    if (!renew) return;
    if (a.id !== renew.id) return fail(`That was ${a.login}. Sign in as ${renew.login} to replace its token.`);
    if (a.broad && !window.confirm(BROAD_WARNING)) return fail("The websites were not updated. Use Update on servers when you are ready.");
    try {
      onConnected(a, await api.gitTokenRefresh(a.id, a.broad));
    } catch (e) {
      fail(`Signed in, but the websites could not be updated: ${errText(e)}. Use Update on servers to try again.`);
    }
  };
  const fail = (m: string) => {
    if (!live.current) return;
    run.current++;
    setErr(m);
    setMode(renew?.kind === "token" ? "token" : "start");
    setDev(null);
  };

  const paste = async () => {
    setErr("");
    setBusy(true);
    try {
      if (!(await require())) return;
      const a = await api.gitTokenConnect(token);
      setToken("");
      if (renew) return void (await renewed(a));
      onConnected(a);
    } catch (e) {
      setErr(errText(e));
    } finally {
      if (live.current) setBusy(false);
    }
  };

  if (mode === "code" && dev)
    return (
      <div className="dp-connect" role="status">
        <p className="dp-lead">Enter this code on the GitHub page that just opened, then approve EdgePane.</p>
        <div className="dp-code" aria-label={`Code ${dev.userCode}`}>
          {dev.userCode}
        </div>
        <div className="dp-actions">
          <button className="btn" onClick={() => void navigator.clipboard?.writeText(dev.userCode).catch(() => {})}>
            Copy the code
          </button>
          <button className="btn" onClick={() => void api.gitOpen(dev.verificationUri).catch(() => {})}>
            Open GitHub again
          </button>
          <button className="btn ghost" onClick={() => fail("")}>
            Cancel
          </button>
        </div>
        <p className="hint small">Waiting for you to approve it…</p>
      </div>
    );

  if (mode === "install" && acct)
    return (
      <div className="dp-connect" role="status">
        <p className="dp-lead">
          <b>Signed in as {acct.login}.</b> Now choose which repositories EdgePane may read. A GitHub page just opened: pick them there and click <b>Install</b>. This continues by itself.
        </p>
        <p className="hint small">Waiting for you to choose repositories…</p>
        <div className="dp-actions">
          <button className="btn" onClick={() => void api.gitOpen(info?.installUrl ?? "").catch(() => {})}>
            Open GitHub again
          </button>
          <button
            className="btn ghost"
            onClick={() => {
              run.current++;
              onConnected(acct);
            }}
          >
            Skip for now
          </button>
        </div>
      </div>
    );

  if (mode === "token")
    return (
      <div className="dp-connect">
        <p className="dp-lead">
          Paste a GitHub token that can only read the repositories you choose. Create one with <b>Contents: Read-only</b> access.
        </p>
        <div className="dp-actions">
          <button className="btn" onClick={() => void api.gitOpen("https://github.com/settings/personal-access-tokens/new").catch(() => {})}>
            Create a token on GitHub
          </button>
        </div>
        <label className="field">
          <span>Token</span>
          <input className="mono" type="password" autoComplete="off" spellCheck={false} value={token} placeholder="github_pat_…" onChange={(e) => setToken(e.target.value)} />
          <small className="muted">It is kept in your encrypted vault on this computer, and copied to a server only for a site you set up there.</small>
        </label>
        {err && (
          <p className="small dp-bad" role="alert">
            {err}
          </p>
        )}
        <div className="dp-actions">
          <button className="btn primary" disabled={busy || token.trim().length < 20} onClick={() => void paste()}>
            {renew ? "Replace token" : "Connect"}
          </button>
          {!renew && (
            <button
              className="btn ghost"
              onClick={() => {
                setMode("start");
                setErr("");
              }}
            >
              Back
            </button>
          )}
        </div>
      </div>
    );

  return (
    <div className="dp-connect">
      <p className="dp-lead">{lead ?? (renew ? `Sign in to GitHub as ${renew.login} again. The new sign-in replaces the old one and is sent to the ${renew.holders.length === 1 ? "website" : "websites"} that use it.` : "Connect GitHub once, pick a repository from your list, and EdgePane works out the rest.")}</p>
      {info?.available ? (
        <div className="dp-actions">
          <button className="btn primary" disabled={busy} onClick={() => void start()}>
            {renew ? "Sign in again" : "Continue with GitHub"}
          </button>
          {!renew && (
            <button className="btn ghost" onClick={() => setMode("token")}>
              Use a token instead
            </button>
          )}
        </div>
      ) : (
        <>
          {info && <p className="hint small">Signing in with GitHub is not set up in this version yet, so use a token.</p>}
          <div className="dp-actions">
            <button className="btn primary" disabled={!info} onClick={() => setMode("token")}>
              Connect with a token
            </button>
          </div>
        </>
      )}
      {err && (
        <p className="small dp-bad" role="alert">
          {err}
        </p>
      )}
    </div>
  );
}
