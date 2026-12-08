import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.js";
import { useToast } from "../components/Toast.jsx";
import Modal from "../components/Modal.jsx";
import { BrandIcon, UiIcon } from "../components/Icons.jsx";
import { JobPanel, useJob } from "../components/Job.jsx";

const CATS = ["All", "Web", "PHP", "Languages", "Databases", "DevOps", "Security", "Tools"];

export default function Apps({ session, openApp }) {
  const toast = useToast();
  const id = session.id;
  const [cat, setCat] = useState(null);
  const [error, setError] = useState("");
  const [q, setQ] = useState("");
  const [tag, setTag] = useState("All");
  const [sel, setSel] = useState(null); // app shown in the detail sheet
  const [confirm, setConfirm] = useState(null); // app pending removal

  const load = useCallback(async () => {
    try {
      setCat(await api.appsCatalog(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    load();
  }, [load]);

  const { job, running, start, dismiss } = useJob((ok) => {
    toast(ok ? "All done" : "That did not finish — see the log", ok ? "info" : "error");
    load();
  });

  const install = (title, packages) => start(title, (jid) => api.appInstall(id, jid, cat.pm, packages), { pkgs: packages });
  const remove = (a) => start(`Removing ${a.label}`, (jid) => api.appRemove(id, jid, cat.pm, [a.package]), { pkgs: [a.package] });

  const apps = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (cat?.apps || []).filter((a) => {
      if (tag === "Installed") return a.installed && (!t || (a.label + a.package).toLowerCase().includes(t));
      return (tag === "All" || a.cat === tag) && (!t || (a.label + a.desc + a.package).toLowerCase().includes(t));
    });
  }, [cat, q, tag]);

  const custom = q.trim().split(/\s+/).filter(Boolean);
  const busy = (a) => running && job.meta?.pkgs?.includes(a.package);
  const counts = useMemo(() => ({ installed: (cat?.apps || []).filter((a) => a.installed).length, total: cat?.apps?.length || 0 }), [cat]);

  const action = (a, big) =>
    a.installed ? (
      <span className="pill ok">Installed</span>
    ) : busy(a) ? (
      <span className="pill">
        <i className="spin" /> Installing
      </span>
    ) : (
      <button className={`btn primary sm get ${big ? "big" : ""}`} disabled={running} onClick={(e) => (e.stopPropagation(), install(`Installing ${a.label}`, [a.package]))}>
        Get
      </button>
    );

  // What each installed app unlocks elsewhere in the desktop.
  const opens = (a) =>
    ({ nginx: "websites", apache: "websites", caddy: "websites", php: "settings", mariadb: "settings", postgresql: "settings", redis: "settings" })[a.id];

  return (
    <div className="page store">
      <div className="store-head">
        <div>
          <h2>Software</h2>
          <span className="muted small">
            {cat ? `${counts.installed} of ${counts.total} installed · ${cat.pm} · runs as root` : "Detecting package manager…"}
          </span>
        </div>
        <div className="search-wrap">
          <UiIcon name="search" size={14} />
          <input className="search" placeholder="Search apps, or type a package name" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
      </div>

      <div className="seg store-tags">
        {[...CATS, "Installed"].map((c) => (
          <button key={c} className={tag === c ? "on" : ""} onClick={() => setTag(c)}>
            {c}
          </button>
        ))}
      </div>

      {error && <div className="error-box">{error}</div>}

      <div className="store-grid">
        {apps.map((a) => (
          <div key={a.id} className={`store-card ${a.installed ? "has" : ""}`} onClick={() => setSel(a)}>
            <BrandIcon id={a.id} cat={a.cat} size={48} />
            <div className="store-info">
              <div className="store-name">{a.label}</div>
              <div className="store-desc">{a.desc}</div>
              <div className="store-pkg">{a.package}</div>
            </div>
            {action(a)}
          </div>
        ))}
      </div>

      {cat && q.trim() && apps.length === 0 && (
        <div className="store-custom">
          <div>
            No catalog match. Install <code>{custom.join(" ")}</code> directly from the {cat.pm} repositories?
          </div>
          <button className="btn primary" disabled={running} onClick={() => install(`Installing ${custom.join(", ")}`, custom)}>
            Install package{custom.length > 1 ? "s" : ""}
          </button>
        </div>
      )}

      <JobPanel job={job} onDismiss={dismiss} />

      {sel && (
        <Modal
          title={sel.label}
          onClose={() => setSel(null)}
          footer={
            <>
              {sel.installed && (
                <button className="btn danger" disabled={running} onClick={() => (setConfirm(sel), setSel(null))}>
                  Remove
                </button>
              )}
              <span className="grow" />
              {sel.installed && opens(sel) && (
                <button className="btn" onClick={() => (openApp(opens(sel)), setSel(null))}>
                  {opens(sel) === "websites" ? "Manage websites" : "Open settings"}
                </button>
              )}
              <button className="btn" onClick={() => setSel(null)}>
                Close
              </button>
              {!sel.installed && (
                <button className="btn primary" disabled={running} onClick={() => (install(`Installing ${sel.label}`, [sel.package]), setSel(null))}>
                  Get
                </button>
              )}
            </>
          }
        >
          <div className="app-sheet">
            <BrandIcon id={sel.id} cat={sel.cat} size={84} />
            <div>
              <div className="app-sheet-name">{sel.label}</div>
              <div className="muted">{sel.desc}</div>
              <div className="app-sheet-meta">
                <span className="pill">{sel.cat}</span>
                <span className={`pill ${sel.installed ? "ok" : ""}`}>{sel.installed ? "Installed" : "Not installed"}</span>
                <code>{sel.package}</code>
              </div>
            </div>
          </div>
        </Modal>
      )}

      {confirm && (
        <Modal
          title={`Remove ${confirm.label}?`}
          onClose={() => setConfirm(null)}
          footer={
            <>
              <button className="btn" onClick={() => setConfirm(null)}>
                Cancel
              </button>
              <button className="btn danger" onClick={() => (remove(confirm), setConfirm(null))}>
                Remove
              </button>
            </>
          }
        >
          <p>
            This uninstalls the <code>{confirm.package}</code> package with {cat.pm}. Its service will stop. Data folders such as databases are usually kept by the package manager, but back up anything important first.
          </p>
        </Modal>
      )}
    </div>
  );
}
