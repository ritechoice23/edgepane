import { useEffect, useRef, useState } from "react";
import { api, errText } from "../../api.ts";
import { useVault } from "../../components/Vault.tsx";
import type { DeviceStart, GitAccount, SignInInfo } from "../../types/git.ts";

interface Props {
  onConnected: (a: GitAccount) => void;
  /** shown above the buttons */
  lead?: string;
}

/** Connect a GitHub account: the sign-in code flow, or a pasted token. The token is kept in the vault and never shown. */
export default function GitHubConnect({ onConnected, lead }: Props) {
  const { require } = useVault();
  const [info, setInfo] = useState<SignInInfo | null>(null);
  const [mode, setMode] = useState<"start" | "code" | "token">("start");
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
        if (p.status === "done" && p.account) return onConnected(p.account);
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
  const fail = (m: string) => {
    if (!live.current) return;
    run.current++;
    setErr(m);
    setMode("start");
    setDev(null);
  };

  const paste = async () => {
    setErr("");
    setBusy(true);
    try {
      if (!(await require())) return;
      onConnected(await api.gitTokenConnect(token));
      setToken("");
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
            Connect
          </button>
          <button
            className="btn ghost"
            onClick={() => {
              setMode("start");
              setErr("");
            }}
          >
            Back
          </button>
        </div>
      </div>
    );

  return (
    <div className="dp-connect">
      <p className="dp-lead">{lead ?? "Connect GitHub once, pick a repository from your list, and EdgePane works out the rest."}</p>
      {info?.available ? (
        <div className="dp-actions">
          <button className="btn primary" disabled={busy} onClick={() => void start()}>
            Continue with GitHub
          </button>
          <button className="btn ghost" onClick={() => setMode("token")}>
            Use a token instead
          </button>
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
