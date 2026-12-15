import { useEffect, useId, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import FolderPicker from "../../components/FolderPicker.tsx";
import Modal from "../../components/Modal.tsx";
import { useVault } from "../../components/Vault.tsx";
import { PROJECTS_ROOT, foundText, slugify } from "../../lib/deploy.ts";
import type { Detected } from "../../types/deploy.ts";
import type { Branches, GitAccount, RepoItem } from "../../types/git.ts";
import GitHubConnect from "./GitHubConnect.tsx";

export interface CloneReq {
  repo: string;
  branch: string;
  dir: string;
  owner: string;
  isolated: boolean;
  /** a connected account whose token the server uses for this repository */
  account: string | null;
  /** where the website is inside the repository, when it is not at the top */
  appDir?: string;
}

const nameOf = (url: string) => (url.trim().replace(/\/+$/, "").split(/[/:]/).pop() || "").replace(/\.git$/, "");

const parentOf = (p: string) => p.replace(/\/+$/, "").replace(/\/[^/]*$/, "") || "/";
const lastOf = (p: string) => p.replace(/\/+$/, "").split("/").pop() || "";

interface Props {
  /** the server, for choosing a folder on it */
  id: string;
  /** folders may be read as an administrator */
  sudo: boolean;
  me: string;
  initial?: Partial<CloneReq>;
  onClose: () => void;
  onGo: (r: CloneReq) => void;
}

/** Get a project onto the server: pick it from a connected GitHub account, or give its address. */
export default function CloneSheet({ id, sudo, me, initial, onClose, onGo }: Props) {
  const { require } = useVault();
  const ids = useId();
  const tabId = (t: "github" | "address") => ids + t;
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
  const [foundErr, setFoundErr] = useState("");
  // not every repository has its site at the top: this is the folder inside it
  const [appDir, setAppDir] = useState(initial?.appDir ?? "");

  const [url, setUrl] = useState(initial?.repo ?? "");
  const [urlBranch, setUrlBranch] = useState(initial?.branch ?? "");
  const [urlAccount, setUrlAccount] = useState(initial?.account ?? "");

  // where the project goes: a place, and the name of the folder made there for it
  const [parent, setParent] = useState(initial?.dir ? parentOf(initial.dir) : PROJECTS_ROOT);
  const [name, setName] = useState(initial?.dir ? lastOf(initial.dir) : "");
  const [nameEdited, setNameEdited] = useState(!!initial?.dir);
  const [override, setOwner] = useState(initial?.owner === "root" ? "" : initial?.owner ?? "");
  const [accountSuffix] = useState(() => crypto.randomUUID().slice(0, 8));
  const [ownerOpen, setOwnerOpen] = useState(false);
  const [browsing, setBrowsing] = useState(false);
  const [installUrl, setInstallUrl] = useState("");
  const [again, setAgain] = useState(0);

  useEffect(() => {
    api.gitSigninInfo().then((i) => setInstallUrl(i.installUrl)).catch(() => {});
  }, []);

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
  }, [account, again]);

  // coming back from GitHub after choosing repositories there looks again by itself
  useEffect(() => {
    const back = () => account && repos?.length === 0 && setAgain((n) => n + 1);
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [account, repos]);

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
    setFoundErr("");
    // wait for the typing to pause before asking GitHub
    const wait = setTimeout(() => {
      api.gitDetect(account, picked, pickedBranch, appDir.trim()).then((d) => live && setFound(d)).catch((e) => live && appDir.trim() && setFoundErr(errText(e)));
    }, appDir ? 450 : 0);
    return () => {
      live = false;
      clearTimeout(wait);
    };
  }, [picked, account, pickedBranch, branches, appDir]);

  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (repos ?? []).filter((r) => !t || r.fullName.toLowerCase().includes(t) || r.description.toLowerCase().includes(t));
  }, [repos, q]);

  const gh = tab === "github";
  const repo = gh ? (repos ?? []).find((r) => r.fullName === picked)?.cloneUrl ?? "" : url.trim();
  const branch = gh ? (pickedBranch === branches?.default ? "" : pickedBranch) : urlBranch.trim();
  const use = gh ? account : urlAccount;
  const folderName = nameEdited ? name : repo ? slugify(nameOf(repo)) : "";
  const folder = parent.trim() && folderName ? `${parent.trim().replace(/\/+$/, "")}/${folderName}` : "";
  const isolated = !override.trim();
  const owner = isolated ? "ep-" + slugify(folderName).slice(0, 18) + "-" + accountSuffix : override.trim();
  const bad =
    !/^(https:\/\/|ssh:\/\/|git@)[^\s'"`$\\]+$/.test(repo) ? (gh ? "Choose a repository." : "Enter the repository address, like https://github.com/you/project.git")
    : !parent.trim().startsWith("/") || /[\s'"`$\\;|&<>]/.test(folder) || !folderName || folderName === "." || folderName === ".." ? "The place must be a full path starting with /, and neither it nor the folder name can have spaces."
    : /^\/|[\s'"`$\\;|&<>*?()[\]{}!#~]/.test(appDir) || appDir.split("/").includes("..") ? "The folder of the website is relative to the top of the repository, like apps/web, without spaces."
    : owner === "root" || !/^[a-z_][a-z0-9_-]{0,31}$/.test(owner) ? "Enter the account that will own the code."
    : "";
  const picking = gh && !!accounts && accounts.length > 0 && !adding;
  const chosen = (accounts ?? []).find((a) => a.id === account);
  const needsApp = chosen?.kind === "app";
  const chooseOnGitHub = () => void api.gitOpen(installUrl).catch((e) => setRepoErr(errText(e)));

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
          <span className="small muted">{isolated ? "Creates an isolated Linux account" : "Existing Linux account"} · {owner}</span>
          <button className="btn primary" disabled={!!bad} onClick={() => onGo({ repo, branch, dir: folder, owner, isolated, account: use || null, appDir: appDir.trim().replace(/^\/+|\/+$/g, "") || undefined })}>
            Get the code
          </button>
        </>
      }
    >
      <div className="seg dp-seg" role="tablist" aria-label="Where the code is">
        {(["github", "address"] as const).map((t) => (
          <button key={t} id={tabId(t)} role="tab" aria-selected={tab === t} aria-controls={ids + "panel"} tabIndex={tab === t ? 0 : -1} className={tab === t ? "on" : ""}
            onClick={() => setTab(t)}
            onKeyDown={(e) => {
              if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
              e.preventDefault();
              const next = e.key === "Home" || e.key === "ArrowLeft" ? "github" : "address";
              setTab(next);
              document.getElementById(tabId(next))?.focus();
            }}>
            {t === "github" ? "GitHub" : "Repository address"}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={ids + "panel"} aria-labelledby={tabId(tab)}>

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
          <ul className="dp-repos" aria-label="Repositories">
            {repos === null && <li className="hint dp-empty">Loading your repositories…</li>}
            {repos !== null && shown.length === 0 && (
              <li className="hint dp-empty">
                {repoErr ||
                  (q
                    ? "No repository matches. If it is not in your list, it may not be shared with EdgePane yet."
                    : needsApp
                      ? "EdgePane can not read any of your repositories yet. GitHub only shares the ones you choose, so choose them first."
                      : "This token can not read any repositories. Give it access to some on GitHub, then look again.")}
              </li>
            )}
            {shown.map((r) => (
              <li key={r.fullName}>
                <button type="button" className={`dp-repo ${picked === r.fullName ? "on" : ""}`} aria-pressed={picked === r.fullName} onClick={() => setPicked(r.fullName)}>
                  <span className="dp-repo-name">{r.fullName}</span>
                  {r.private && <span className="pill">Private</span>}
                  {r.description && <span className="dp-repo-desc muted small">{r.description}</span>}
                </button>
              </li>
            ))}
          </ul>
          <p className="small muted dp-more">
            Not seeing a repository?{" "}
            {needsApp && installUrl && (
              <button type="button" className="dp-link" onClick={chooseOnGitHub}>
                Choose repositories on GitHub
              </button>
            )}
            {needsApp && installUrl ? " or " : ""}
            <button type="button" className="dp-link" onClick={() => setAgain((n) => n + 1)}>
              look again
            </button>
            .
          </p>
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
          {picked && foundErr && <p className="small dp-bad" role="status">{foundErr}</p>}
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
        <div className="dp-sheet dp-where">
          <div className="form-grid">
            <div className="field span2">
              <span>Where to keep it on the server</span>
              <div className="dp-pathrow">
                <input className="mono" value={parent} aria-label="Folder to keep it in" placeholder={PROJECTS_ROOT} spellCheck={false} onChange={(e) => setParent(e.target.value)} />
                <button type="button" className="btn" onClick={() => setBrowsing(true)}>
                  Browse…
                </button>
              </div>
            </div>
            <label className="field">
              <span>Folder name</span>
              <input
                className="mono"
                value={folderName}
                aria-label="Name of the project's folder"
                placeholder="project"
                spellCheck={false}
                onChange={(e) => {
                  setNameEdited(true);
                  setName(e.target.value);
                }}
              />
            </label>
            <label className="field">
              <span>Folder of the website in the repository</span>
              <input className="mono" value={appDir} aria-label="Folder of the website in the repository" placeholder="empty: the top" spellCheck={false} onChange={(e) => setAppDir(e.target.value)} />
            </label>
          </div>
          <p className="small muted dp-hint">
            If the website is not at the top of the repository, for example in <b className="mono">apps/web</b> or <b className="mono">frontend</b>, enter that folder. Builds and the website run from there; the whole repository is still fetched.
          </p>
          <p className="small muted dp-hint">
            {folder ? (
              <>
                It is saved at <b className="mono">{folder}</b>. The folder is made for you; if it already exists it must be empty.
              </>
            ) : (
              "Pick a place, or type a full path. EdgePane keeps everything it makes in one folder so it is easy to find."
            )}
          </p>
          <p className="small muted dp-hint">
            Builds and application processes use <b className="mono">{owner}</b>.{" "}
            <button type="button" className="dp-link" onClick={() => setOwnerOpen(!ownerOpen)} aria-expanded={ownerOpen}>
              {ownerOpen ? "Hide" : "Change"}
            </button>
          </p>
          {ownerOpen && (
            <label className="field">
              <span>Account that owns the files</span>
              <input className="mono" value={override} placeholder={me === "root" ? "Automatic" : me} spellCheck={false} onChange={(e) => setOwner(e.target.value)} />
              <small className="muted">Leave empty to create an isolated account. Use an existing non-root account only when sharing is intentional.</small>
            </label>
          )}
        </div>
      )}
      </div>
      {browsing && (
        <FolderPicker
          id={id}
          sudo={sudo}
          start={parent.trim() || PROJECTS_ROOT}
          title="Where to keep the project"
          onClose={() => setBrowsing(false)}
          onPick={(p) => {
            setParent(p);
            setBrowsing(false);
          }}
        />
      )}
      {bad && (gh ? !!picked : !!url.trim()) && <p className="small dp-bad">{bad}</p>}
    </Modal>
  );
}
