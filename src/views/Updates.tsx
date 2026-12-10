import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { Repo, RepoCheck, Repos, UpdateAction, UpdateInfo } from "../types/manage.ts";
import { affected, fixKey, issuesFor } from "./repoCheck.ts";

type Tab = "updates" | "repos" | "clean";

/** [title, help, button label, job title, action] */
const CLEAN_ACTIONS: [string, string, string, string, UpdateAction][] = [
  ["Upgrade with new dependencies", "Also installs or removes packages when an update needs it (dist-upgrade / full upgrade).", "Full upgrade", "Full upgrade", "full"],
  ["Remove unused packages", "Frees disk space taken by packages nothing depends on any more.", "Remove", "Removing unused packages", "autoremove"],
  ["Clear the download cache", "Deletes downloaded package files that are no longer needed.", "Clean", "Cleaning the package cache", "clean"],
];

const ago = (secs: number | null) => {
  if (!secs) return "never checked";
  const d = Math.max(0, Date.now() / 1000 - secs);
  if (d < 90) return "just now";
  if (d < 3600) return `${Math.round(d / 60)} min ago`;
  if (d < 172800) return `${Math.round(d / 3600)} h ago`;
  return `${Math.round(d / 86400)} days ago`;
};

interface AddRepoProps {
  onClose: () => void;
  onAdd: (spec: string) => void;
  pm?: string;
}

function AddRepo({ onClose, onAdd, pm }: AddRepoProps) {
  const [spec, setSpec] = useState("");
  const apt = pm === "apt-get";
  return (
    <Modal
      title="Add repository"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!apt || !spec.trim()} onClick={() => onAdd(spec.trim())}>
            Add & refresh
          </button>
        </>
      }
    >
      {!apt ? (
        <p className="muted">Adding repositories from here works on Debian and Ubuntu servers. On this system, add a .repo file to /etc/yum.repos.d with the Files app.</p>
      ) : (
        <label className="field">
          <span>PPA or repository line</span>
          <input autoFocus className="mono" placeholder="ppa:ondrej/php" value={spec} onChange={(e) => setSpec(e.target.value)} />
          <em>
            Examples: <code>ppa:ondrej/php</code> or <code>deb [signed-by=/usr/share/keyrings/x.gpg] https://example.com/apt stable main</code>. Repositories that need a signing key must have it installed first.
          </em>
        </label>
      )}
    </Modal>
  );
}

const ENTRY_HELP: Record<string, string> = {
  list: "One line: deb [options] address suite components. Put # in front to keep it switched off.",
  sources: "A deb822 block: Types, URIs, Suites and Components, one per line, with no blank lines.",
  repo: "One [section] followed by its settings, such as name=, baseurl=, enabled= and gpgcheck=.",
};

interface EditRepoProps {
  repo: Repo;
  onClose: () => void;
  onSave: (text: string) => Promise<void>;
  load: () => Promise<string>;
}

function EditRepo({ repo, onClose, onSave, load }: EditRepoProps) {
  const [text, setText] = useState<string | null>(null);
  const [orig, setOrig] = useState("");
  const [err, setErr] = useState("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    load()
      .then((t) => (setText(t), setOrig(t)))
      .catch((e) => setErr(errText(e)));
    // loaded once when the dialog opens
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const save = async () => {
    if (text === null) return;
    setSaving(true);
    setErr("");
    try {
      await onSave(text);
    } catch (e) {
      setErr(errText(e));
      setSaving(false);
    }
  };
  return (
    <Modal
      title={`Edit ${repo.name}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={text === null || saving || text.trim() === orig.trim()} onClick={save}>
            {saving ? "Saving…" : "Save"}
          </button>
        </>
      }
    >
      <label className="field">
        <span>
          Entry in <code>{repo.file}</code>
        </span>
        <textarea className="mono" rows={8} spellCheck={false} autoFocus disabled={text === null} value={text ?? "Loading…"} onChange={(e) => setText(e.target.value)} />
        <em>{ENTRY_HELP[repo.kind] ?? ""} The previous version of the file is kept next to it as .edgepane-bak.</em>
      </label>
      {err && <div className="error-box pre">{err}</div>}
    </Modal>
  );
}

export default function Updates({ session }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [tab, setTab] = useState<Tab>("updates");
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [repos, setRepos] = useState<Repos | null>(null);
  const [error, setError] = useState("");
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<Repo | null>(null);
  const [editing, setEditing] = useState<Repo | null>(null);
  const [check, setCheck] = useState<RepoCheck | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkErr, setCheckErr] = useState("");
  const [picked, setPicked] = useState<Set<string>>(new Set()); // fixes ticked for "Apply"
  const checkedOnce = useRef(false); // the check runs by itself the first time Repositories is opened
  const repairing = useRef(false); // the running job is a repository repair, so check again when it ends
  const [dirty, setDirty] = useState(false); // repos changed, lists need a refresh
  const [reboot, setReboot] = useState(false);

  const loadInfo = useCallback(async () => {
    try {
      setInfo(await api.updatesCheck(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);
  const loadRepos = useCallback(async () => {
    try {
      setRepos(await api.reposList(id));
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    loadInfo();
    loadRepos();
  }, [loadInfo, loadRepos]);

  /** Refresh the package lists and see which repositories have problems. */
  const runCheck = useCallback(async () => {
    setChecking(true);
    setCheckErr("");
    try {
      const c = await api.reposCheck(id);
      setCheck(c);
      setPicked(new Set(c.fixes.map(fixKey)));
      void loadInfo();
    } catch (e) {
      setCheckErr(errText(e));
    } finally {
      setChecking(false);
    }
  }, [id, loadInfo]);

  const { job, running, start, dismiss, panel } = useJob((ok: boolean) => {
    toast(ok ? "Finished" : "That did not finish — see the log", ok ? "info" : "error");
    setSel(new Set());
    loadInfo();
    loadRepos();
    if (repairing.current) {
      repairing.current = false;
      void runCheck(); // confirm the repair worked
    }
  }, id);

  useEffect(() => {
    if (tab === "repos" && !running && !checkedOnce.current) {
      checkedOnce.current = true;
      void runCheck();
    }
  }, [tab, running, runCheck]);

  const chosen = (check?.fixes ?? []).filter((f) => picked.has(fixKey(f)));
  const applyFixes = () => {
    repairing.current = true;
    start(`Fixing ${chosen.length} repository problem${chosen.length > 1 ? "s" : ""}`, (jid: string) =>
      api.jobFixMany(id, jid, chosen.map((f) => ({ id: f.id, target: f.target })))
    );
  };
  const togglePick = (k: string) =>
    setPicked((p) => {
      const n = new Set(p);
      n.has(k) ? n.delete(k) : n.add(k);
      return n;
    });

  const run = (title: string, action: UpdateAction, packages?: string[]) => start(title, (jid: string) => api.updatesRun(id, jid, action, packages));

  const list = info?.upgradable || [];
  const security = list.filter((u) => u.security).length;
  const allOn = list.length > 0 && sel.size === list.length;
  const toggleSel = (n: string) =>
    setSel((s) => {
      const x = new Set(s);
      x.has(n) ? x.delete(n) : x.add(n);
      return x;
    });

  const toggleRepo = async (r: Repo) => {
    try {
      await api.repoToggle(id, r.file, r.kind, r.index, r.section, !r.enabled);
      setDirty(true);
      loadRepos();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const saveEntry = async (text: string) => {
    const r = editing;
    if (!r) return;
    await api.repoEntrySave(id, r.file, r.kind, r.index, r.section, text);
    setEditing(null);
    setDirty(true);
    toast("Repository saved");
    loadRepos();
  };

  const doRemove = async () => {
    const r = removing;
    setRemoving(null);
    if (!r) return;
    try {
      await api.repoRemove(id, r.file);
      setDirty(true);
      toast("Repository removed");
      loadRepos();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const doReboot = async () => {
    setReboot(false);
    try {
      await api.powerAction(id, "reboot");
      toast("Rebooting…");
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const status = useMemo(() => {
    if (!info) return { tone: "", title: "Checking…", sub: "" };
    if (list.length === 0) return { tone: "ok", title: "Everything is up to date", sub: `Last checked ${ago(info.checkedAt)}` };
    return {
      tone: security ? "bad" : "warn",
      title: `${list.length} update${list.length > 1 ? "s" : ""} available`,
      sub: `${security ? `${security} security · ` : ""}last checked ${ago(info.checkedAt)}`,
    };
  }, [info, list.length, security]);

  return (
    <div className="page updates">
      <div className="upd-hero">
        <div className={`upd-badge ${status.tone}`}>
          <UiIcon name={list.length ? "software" : "shield"} size={26} stroke={1.6} />
        </div>
        <div className="grow">
          <h2>{status.title}</h2>
          <div className="muted">
            {status.sub}
            {info && ` · ${info.pm}`}
          </div>
        </div>
        <div className="head-actions">
          <button className="btn" disabled={running} onClick={() => run("Checking for updates", "refresh")}>
            Check now
          </button>
          <button className="btn primary" disabled={running || list.length === 0} onClick={() => run("Updating all packages", "upgrade")}>
            Update all
          </button>
        </div>
      </div>

      {info?.rebootRequired && (
        <div className="warn-box row">
          <span>A restart is needed to finish installing some updates (for example a new kernel).</span>
          <button className="btn sm" onClick={() => setReboot(true)}>
            Reboot…
          </button>
        </div>
      )}
      {error && <div className="error-box pre">{error}</div>}

      <div className="cron-bar">
        <div className="seg">
          <button className={tab === "updates" ? "on" : ""} onClick={() => setTab("updates")}>
            Updates
          </button>
          <button className={tab === "repos" ? "on" : ""} onClick={() => setTab("repos")}>
            Repositories
          </button>
          <button className={tab === "clean" ? "on" : ""} onClick={() => setTab("clean")}>
            Maintenance
          </button>
        </div>
        {tab === "updates" && sel.size > 0 && (
          <button className="btn primary sm" disabled={running} onClick={() => run(`Updating ${sel.size} package${sel.size > 1 ? "s" : ""}`, "upgrade", [...sel])}>
            Update {sel.size} selected
          </button>
        )}
        {tab === "repos" && (
          <button className="btn primary sm" onClick={() => setAdding(true)}>
            <UiIcon name="plus" size={13} stroke={2.2} /> Add repository
          </button>
        )}
      </div>

      {tab === "updates" && list.length > 0 && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th style={{ width: 30 }}>
                  <input type="checkbox" checked={allOn} onChange={() => setSel(allOn ? new Set() : new Set(list.map((u) => u.name)))} />
                </th>
                <th>Package</th>
                <th>Installed</th>
                <th>Available</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {list.map((u) => (
                <tr key={u.name}>
                  <td>
                    <input type="checkbox" checked={sel.has(u.name)} onChange={() => toggleSel(u.name)} />
                  </td>
                  <td>
                    <b>{u.name}</b>
                  </td>
                  <td className="mono muted">{u.from || "—"}</td>
                  <td className="mono">{u.to}</td>
                  <td>{u.security && <span className="pill bad">security</span>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {tab === "updates" && info && list.length === 0 && (
        <div className="empty-state">
          <UiIcon name="shield" size={44} stroke={1.3} />
          <h3>You're all set</h3>
          <p className="muted">Press “Check now” to look for new packages. The list is only as fresh as the last check.</p>
        </div>
      )}

      {tab === "repos" && (
        <>
          {dirty && (
            <div className="warn-box row">
              <span>Repositories changed. Refresh the package lists to pick up the difference.</span>
              <button className="btn sm primary" disabled={running} onClick={() => (setDirty(false), run("Refreshing package lists", "refresh"))}>
                Refresh now
              </button>
            </div>
          )}
          <div className={`repo-check ${checking || checkErr || !check ? "" : check.ok ? "ok" : "bad"}`}>
            <div className="repo-check-head">
              {checking && <i className="spin" />}
              <div className="grow">
                <b>
                  {checking
                    ? "Checking repositories…"
                    : checkErr
                      ? "Could not check the repositories"
                      : !check
                        ? "Repositories not checked yet"
                        : check.ok
                          ? "All repositories are working"
                          : check.fixes.length
                            ? `${check.fixes.length} problem${check.fixes.length > 1 ? "s" : ""} found`
                            : "The package manager reported errors"}
                </b>
                <div className="muted small">
                  {checking
                    ? "Refreshing the package lists to see which repositories have problems."
                    : check
                      ? `Last checked ${ago(check.checkedAt)}.${check.fixes.length ? " Untick any fix you do not want, then apply." : ""}`
                      : "Refreshes the package lists and reports anything that stops updates."}
                </div>
              </div>
              <button className="btn sm" disabled={checking || running} onClick={() => void runCheck()}>
                Check again
              </button>
            </div>
            {checkErr && <div className="error-box pre">{checkErr}</div>}
            {!checking && check && check.fixes.length > 0 && (
              <>
                <div className="repo-check-list">
                  {check.fixes.map((f) => (
                    <label key={fixKey(f)} className="repo-fix">
                      <input type="checkbox" checked={picked.has(fixKey(f))} onChange={() => togglePick(fixKey(f))} />
                      <div className="grow">
                        <b>{f.title}</b>
                        {f.repos.length > 0 && <span className="muted small"> · {affected(f)}</span>}
                        <div className="muted small">{f.detail}</div>
                      </div>
                    </label>
                  ))}
                </div>
                <div className="repo-check-foot">
                  <button className="btn primary" disabled={running || chosen.length === 0} onClick={applyFixes}>
                    Apply {chosen.length} fix{chosen.length === 1 ? "" : "es"}
                  </button>
                </div>
              </>
            )}
            {!checking && check && !check.ok && check.fixes.length === 0 && (
              <>
                <p className="muted small">There is no automatic fix for this. What the package manager printed:</p>
                <pre className="log term-log">{check.output}</pre>
              </>
            )}
          </div>
          {repos && repos.repos.length === 0 && (
            <div className="empty-state">
              <h3>No repositories found</h3>
              <p className="muted">Repository management supports apt (Debian, Ubuntu) and dnf/yum (Fedora, RHEL, Rocky, Alma).</p>
            </div>
          )}
          <div className="cron-list">
            {(repos?.repos || []).map((r) => (
              <div key={r.id} className={`cron-row ${r.enabled ? "" : "off"}`}>
                <button className={`switch ${r.enabled ? "on" : ""}`} onClick={() => toggleRepo(r)} title={r.enabled ? "Turn off" : "Turn on"}>
                  <i />
                </button>
                <div className="cron-main">
                  <div className="cron-when">
                    {r.name} {r.suite && <span className="cron-note">· {r.suite}</span>} {r.components && <span className="cron-note">· {r.components}</span>}
                  </div>
                  <div className="cron-cmd" title={r.uri}>
                    {r.uri}
                  </div>
                  {r.enabled && !checking && issuesFor(check?.fixes ?? [], r).map((f) => (
                    <div key={fixKey(f)} className="repo-issue">
                      Problem: {f.title}
                    </div>
                  ))}
                </div>
                <code className="cron-sched">{r.file.split("/").pop()}</code>
                <button className="tbtn" title="Edit" onClick={() => setEditing(r)}>
                  <UiIcon name="edit" size={14} />
                </button>
                {r.removable && (
                  <button className="tbtn danger" title="Remove" onClick={() => setRemoving(r)}>
                    <UiIcon name="trash" size={14} />
                  </button>
                )}
              </div>
            ))}
          </div>
        </>
      )}

      {tab === "clean" && (
        <div className="set-card">
          {CLEAN_ACTIONS.map(([t, d, b, title, action]) => (
            <div key={action} className="set-row">
              <div className="set-label">
                <div className="set-name">{t}</div>
                <div className="set-help">{d}</div>
              </div>
              <button className="btn" disabled={running} onClick={() => run(title, action)}>
                {b}
              </button>
            </div>
          ))}
        </div>
      )}

      <JobPanel {...panel} />

      {adding && (
        <AddRepo
          pm={repos?.pm}
          onClose={() => setAdding(false)}
          onAdd={(spec) => {
            setAdding(false);
            start("Adding repository", (jid: string) => api.repoAdd(id, jid, spec));
          }}
        />
      )}

      {editing && (
        <EditRepo
          repo={editing}
          onClose={() => setEditing(null)}
          load={() => api.repoEntryGet(id, editing.file, editing.kind, editing.index, editing.section)}
          onSave={saveEntry}
        />
      )}

      {removing && (
        <Modal
          title="Remove this repository?"
          form
          onClose={() => setRemoving(null)}
          footer={
            <>
              <button className="btn" onClick={() => setRemoving(null)}>
                Cancel
              </button>
              <button className="btn danger-fill" onClick={doRemove}>
                Remove
              </button>
            </>
          }
        >
          <p>
            <b>{removing.name}</b> will be deleted from <code>{removing.file}</code>. A copy is kept in /root/.edgepane-removed. Packages already installed from it stay, but stop receiving updates.
          </p>
        </Modal>
      )}

      {reboot && (
        <Modal
          title="Reboot this server?"
          form
          onClose={() => setReboot(false)}
          footer={
            <>
              <button className="btn" onClick={() => setReboot(false)}>
                Cancel
              </button>
              <button className="btn danger-fill" onClick={doReboot}>
                Reboot
              </button>
            </>
          }
        >
          <p>Your connection will close. Reconnect after about a minute.</p>
        </Modal>
      )}
    </div>
  );
}
