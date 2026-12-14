import { useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { useVault } from "../../components/Vault.tsx";
import { foundText, slugify } from "../../lib/deploy.ts";
import type { Detected } from "../../types/deploy.ts";
import type { Branches, GitAccount, RepoItem } from "../../types/git.ts";
import GitHubConnect from "./GitHubConnect.tsx";

export interface CloneReq {
  repo: string;
  branch: string;
  dir: string;
  owner: string;
  /** a connected account whose token the server uses for this repository */
  account: string | null;
}

const nameOf = (url: string) => (url.trim().replace(/\/+$/, "").split(/[/:]/).pop() || "").replace(/\.git$/, "");

interface Props {
  me: string;
  initial?: Partial<CloneReq>;
  onClose: () => void;
  onGo: (r: CloneReq) => void;
}

/** Get a project onto the server: pick it from a connected GitHub account, or give its address. */
export default function CloneSheet({ me, initial, onClose, onGo }: Props) {
  const { require } = useVault();
  const [accounts, setAccounts] = useState<GitAccount[] | null>(null);
  const [account, setAccount] = useState("");
  const [adding, setAdding] = useState(false);
  const [tab, setTab] = useState<"github" | "address">(initial?.repo ? "address" : "github");
  const [repos, setRepos] = useState<RepoItem[] | null>(null);
  const [repoErr, setRepoErr] = useState("");
  const [q, setQ] = useState("");
  const [picked, setPicked] = useState("");
  const [branches, setBranches] = useState<Branches | null>(null);
  const [pickedBranch, setPickedBranch] = useState("");
  const [found, setFound] = useState<Detected | null>(null);

  const [url, setUrl] = useState(initial?.repo ?? "");
  const [urlBranch, setUrlBranch] = useState(initial?.branch ?? "");
  const [urlAccount, setUrlAccount] = useState(initial?.account ?? "");

  const [dir, setDir] = useState(initial?.dir ?? "");
  const [owner, setOwner] = useState(initial?.owner ?? me);
  const [dirEdited, setDirEdited] = useState(!!initial?.dir);

  useEffect(() => {
    let live = true;
    api.gitAccounts().then((l) => {
      if (!live) return;
      const open = l.filter((a) => !a.disconnected);
      setAccounts(open);
      setAccount((c) => c || open[0]?.id || "");
    }).catch(() => live && setAccounts([]));
    return () => {
      live = false;
    };
  }, []);

  // the person's repositories, for the chosen account
  useEffect(() => {
    if (!account) return;
    let live = true;
    setRepos(null);
    setRepoErr("");
    setPicked("");
    const load = async () => {
      try {
        return await api.gitRepos(account);
      } catch (e) {
        if (errText(e) !== "VAULT_LOCKED") throw e;
        if (!(await require())) throw new Error("Unlock the vault to see the repositories.");
        return api.gitRepos(account);
      }
    };
    load().then((r) => live && setRepos(r)).catch((e) => live && (setRepos([]), setRepoErr(errText(e))));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [account]);

  // its branches, and what kind of project it is
  useEffect(() => {
    if (!picked || !account) return;
    let live = true;
    setBranches(null);
    setPickedBranch("");
    setFound(null);
    api.gitBranches(account, picked).then((b) => {
      if (!live) return;
      setBranches(b);
      setPickedBranch(b.default);
    }).catch(() => live && setBranches({ default: "", names: [], private: false }));
    return () => {
      live = false;
    };
  }, [picked, account]);
  useEffect(() => {
    if (!picked || !account || !branches) return;
    let live = true;
    setFound(null);
    api.gitDetect(account, picked, pickedBranch).then((d) => live && setFound(d)).catch(() => {});
    return () => {
      live = false;
    };
  }, [picked, account, pickedBranch, branches]);

  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (repos ?? []).filter((r) => !t || r.fullName.toLowerCase().includes(t) || r.description.toLowerCase().includes(t));
  }, [repos, q]);

  const gh = tab === "github";
  const repo = gh ? (repos ?? []).find((r) => r.fullName === picked)?.cloneUrl ?? "" : url.trim();
  const branch = gh ? (pickedBranch === branches?.default ? "" : pickedBranch) : urlBranch.trim();
  const use = gh ? account : urlAccount;
  const folder = dirEdited ? dir : repo ? `/var/www/${slugify(nameOf(repo))}` : "";
  const bad =
    !/^(https:\/\/|ssh:\/\/|git@)[^\s'"`$\\]+$/.test(repo) ? (gh ? "Choose a repository." : "Enter the repository address, like https://github.com/you/project.git")
    : !folder.startsWith("/") || /[\s'"`$\\;|&<>]/.test(folder) || folder === "/" ? "The folder must be an absolute path without spaces."
    : !/^[a-z_][a-z0-9_-]{0,31}$/.test(owner) ? "Enter the account that will own the code."
    : "";
  const picking = gh && !!accounts && accounts.length > 0 && !adding;
  const chosen = (accounts ?? []).find((a) => a.id === account);

  return (
    <Modal
      title="Get the code from a repository"
      onClose={onClose}
      wide
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!!bad} onClick={() => onGo({ repo, branch, dir: folder, owner, account: use || null })}>
            Get the code
          </button>
        </>
      }
    >
      <div className="seg dp-seg" role="tablist" aria-label="Where the code is">
        <button role="tab" aria-selected={gh} className={gh ? "on" : ""} onClick={() => setTab("github")}>
          GitHub
        </button>
        <button role="tab" aria-selected={!gh} className={!gh ? "on" : ""} onClick={() => setTab("address")}>
          Repository address
        </button>
      </div>

      {gh && accounts === null && <p className="hint">Looking for your GitHub accounts…</p>}

      {gh && accounts && (accounts.length === 0 || adding) && (
        <GitHubConnect
          lead={adding ? "Connect another GitHub account." : undefined}
          onConnected={(a) => {
            setAccounts((l) => [...(l ?? []).filter((x) => x.id !== a.id), a]);
            setAccount(a.id);
            setAdding(false);
          }}
        />
      )}
      {adding && (
        <button className="dp-link small" onClick={() => setAdding(false)}>
          Back to the repositories
        </button>
      )}

      {picking && (
        <div className="dp-pick">
          <div className="dp-pick-top">
            <label className="field">
              <span>Account</span>
              <select value={account} onChange={(e) => setAccount(e.target.value)}>
                {accounts!.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.login}
                  </option>
                ))}
              </select>
            </label>
            <button className="btn sm" onClick={() => setAdding(true)}>
              Add another account…
            </button>
          </div>
          {chosen?.expiring && (
            <p className="small dp-warn" role="status">
              This sign-in expires, so automatic deploys will stop working when it does. A token that does not expire avoids that.
            </p>
          )}
          <input className="dp-search" type="search" placeholder="Search your repositories" aria-label="Search your repositories" value={q} onChange={(e) => setQ(e.target.value)} />
          <ul className="dp-repos" role="listbox" aria-label="Repositories">
            {repos === null && <li className="hint dp-empty">Loading your repositories…</li>}
            {repos !== null && shown.length === 0 && (
              <li className="hint dp-empty">{repoErr || (q ? "No repository matches." : "This account can not read any repositories yet. Choose which ones EdgePane may read on GitHub, then come back.")}</li>
            )}
            {shown.map((r) => (
              <li key={r.fullName} role="option" aria-selected={picked === r.fullName}>
                <button type="button" className={`dp-repo ${picked === r.fullName ? "on" : ""}`} onClick={() => setPicked(r.fullName)}>
                  <span className="dp-repo-name">{r.fullName}</span>
                  {r.private && <span className="pill">Private</span>}
                  {r.description && <span className="dp-repo-desc muted small">{r.description}</span>}
                </button>
              </li>
            ))}
          </ul>
          {picked && (
            <label className="field">
              <span>Branch</span>
              <select value={pickedBranch} disabled={!branches} onChange={(e) => setPickedBranch(e.target.value)}>
                {(branches?.names.length ? branches.names : [pickedBranch]).map((b) => (
                  <option key={b} value={b}>
                    {b}
                    {b === branches?.default ? " (default)" : ""}
                  </option>
                ))}
              </select>
            </label>
          )}
          {picked && found && <p className="small dp-found">{foundText(found)}</p>}
        </div>
      )}

      {!gh && (
        <div className="form-grid dp-sheet">
          <label className="field span2">
            <span>Repository</span>
            <input autoFocus className="mono" value={url} placeholder="https://github.com/you/project.git" spellCheck={false} onChange={(e) => setUrl(e.target.value)} />
            <small className="muted">A public repository works as it is. Any Git host works if the server can already reach it.</small>
          </label>
          <label className="field">
            <span>Branch</span>
            <input className="mono" value={urlBranch} placeholder="the default branch" spellCheck={false} onChange={(e) => setUrlBranch(e.target.value)} />
          </label>
          <label className="field">
            <span>GitHub account</span>
            <select value={urlAccount} onChange={(e) => setUrlAccount(e.target.value)}>
              <option value="">None (a public repository)</option>
              {(accounts ?? []).map((a) => (
                <option key={a.id} value={a.id}>
                  {a.login}
                </option>
              ))}
            </select>
          </label>
        </div>
      )}

      {(!gh || picking) && (
        <div className="form-grid dp-sheet">
          <label className="field">
            <span>Runs as</span>
            <input className="mono" value={owner} spellCheck={false} onChange={(e) => setOwner(e.target.value)} />
          </label>
          <label className="field">
            <span>Put it in</span>
            <input
              className="mono"
              value={folder}
              placeholder="/var/www/project"
              spellCheck={false}
              onChange={(e) => {
                setDirEdited(true);
                setDir(e.target.value);
              }}
            />
          </label>
          <small className="muted span2">The folder is created if it does not exist, and must be empty.</small>
        </div>
      )}
      {bad && (gh ? !!picked : !!url.trim()) && <p className="small dp-bad">{bad}</p>}
    </Modal>
  );
}
