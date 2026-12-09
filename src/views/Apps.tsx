import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import type { AppInfo, Catalog } from "../types/core.ts";
import type { AppId, AppViewProps } from "../os/registry.tsx";

interface PendingRemoval {
  label: string;
  package: string;
}

/** The job's `meta` is whatever `start` was given; here that is `{ pkgs }`. */
const metaPkgs = (meta: unknown): string[] | undefined =>
  typeof meta === "object" && meta !== null && "pkgs" in meta && Array.isArray(meta.pkgs) ? (meta.pkgs as string[]) : undefined;

const CATS = ["All", "Web", "Languages", "Databases", "DevOps", "Security", "Tools"];

export default function Apps({ session, openApp }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [cat, setCat] = useState<Catalog | null>(null);
  const [error, setError] = useState("");
  const [q, setQ] = useState("");
  const [tag, setTag] = useState("All");
  const [selId, setSelId] = useState<string | null>(null); // app shown in the detail sheet
  const [confirm, setConfirm] = useState<PendingRemoval | null>(null); // { label, package } pending removal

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

  const { job, running, start, dismiss } = useJob((ok: boolean) => {
    toast(ok ? "All done" : "That did not finish — see the log", ok ? "info" : "error");
    load();
  });

  const install = (title: string, packages: string[]) => start(title, (jid: string) => api.appInstall(id, jid, cat!.pm, packages), { pkgs: packages });
  const remove = (a: PendingRemoval) => start(`Removing ${a.label}`, (jid: string) => api.appRemove(id, jid, cat!.pm, [a.package]), { pkgs: [a.package] });
  // Derived from the catalog so the sheet refreshes itself after an install or removal finishes.
  const sel = useMemo(() => (cat?.apps || []).find((a) => a.id === selId) || null, [cat, selId]);
  const extensions = useMemo(() => (sel ? (cat?.apps || []).filter((a) => a.parent === sel.id) : []), [cat, sel]);
  const setSel = (a: AppInfo | null) => setSelId(a ? a.id : null);

  const apps = useMemo(() => {
    const t = q.trim().toLowerCase();
    const all = cat?.apps || [];
    const text = (a: AppInfo) => (a.label + a.desc + a.package).toLowerCase();
    // Add-ons (PHP extensions) live inside their parent's sheet; a search that hits one surfaces the parent.
    const hit = (a: AppInfo) => !t || text(a).includes(t) || all.some((x) => x.parent === a.id && text(x).includes(t));
    return all.filter((a) => {
      if (a.parent) return false;
      if (tag === "Installed") return (a.installed || all.some((x) => x.parent === a.id && x.installed)) && hit(a);
      return (tag === "All" || a.cat === tag) && hit(a);
    });
  }, [cat, q, tag]);

  const custom = q.trim().split(/\s+/).filter(Boolean);
  const busy = (a: AppInfo) => running && (metaPkgs(job?.meta)?.includes(a.package) || a.variants?.some((v) => metaPkgs(job?.meta)?.includes(v.package)));
  const counts = useMemo(() => ({ installed: (cat?.apps || []).filter((a) => !a.parent && a.installed).length, total: (cat?.apps || []).filter((a) => !a.parent).length }), [cat]);

  const action = (a: AppInfo, big?: boolean) =>
    a.installed ? (
      <span className="pill ok">Installed</span>
    ) : busy(a) ? (
      <span className="pill">
        <i className="spin" /> Installing
      </span>
    ) : (
      <button
        className={`btn primary sm get ${big ? "big" : ""}`}
        disabled={running}
        onClick={(e) => (e.stopPropagation(), a.variants.length ? setSel(a) : install(`Installing ${a.label}`, [a.package]))}
      >
        {a.variants.length ? "Choose" : "Get"}
      </button>
    );

  // What each installed package unlocks elsewhere in the desktop.
  const opens = (a: AppInfo): AppId | undefined =>
    ({ nginx: "websites", apache: "websites", caddy: "websites", php: "settings", mariadb: "settings", mysql: "settings", postgresql: "settings", redis: "settings" } as Record<string, AppId>)[a.id];

  return (
    <div className="page store">
      <div className="store-head">
        <div>
          <h2>Packages</h2>
          <span className="muted small">
            {cat ? `${counts.installed} of ${counts.total} installed · ${cat.pm} · ${cat.source === "custom" ? "custom list" : "built-in list"} · runs as root` : "Detecting package manager…"}
          </span>
        </div>
        <div className="search-wrap">
          <UiIcon name="search" size={14} />
          <input className="search" placeholder="Search packages, or type a package name" value={q} onChange={(e) => setQ(e.target.value)} />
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
              <div className="store-pkg">
                {a.variants.some((v) => v.installed)
                  ? `Installed: ${a.variants.filter((v) => v.installed).map((v) => v.label).join(", ")}`
                  : `${a.package || a.variants[0]?.package}${a.version ? ` · ${a.version}` : ""}`}
              </div>
            </div>
            {action(a)}
          </div>
        ))}
      </div>

      {cat && q.trim() && apps.length === 0 && (
        <div className="store-custom">
          <div>
            No match in the package list. Install <code>{custom.join(" ")}</code> directly from the {cat.pm} repositories?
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
              {sel.installed && !sel.variants.length && (
                <button className="btn danger" disabled={running} onClick={() => (setConfirm({ label: sel.label, package: sel.package }), setSel(null))}>
                  Remove
                </button>
              )}
              <span className="grow" />
              {sel.installed && opens(sel) && (
                <button className="btn" onClick={() => (openApp(opens(sel)!), setSel(null))}>
                  {opens(sel) === "websites" ? "Manage websites" : "Open settings"}
                </button>
              )}
              <button className="btn" onClick={() => setSel(null)}>
                Close
              </button>
              {!sel.installed && !sel.variants.length && (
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
                {sel.version && <span className="pill">Version {sel.version}</span>}
              </div>
            </div>
          </div>
          {extensions.length > 0 && (
            <div className="variant-list">
              <div className="muted small">Extensions</div>
              {extensions.map((x) => (
                <div key={x.id} className="variant-row">
                  <div className="grow">
                    <b>{x.label}</b>
                    <span className="muted small">{x.desc}</span>
                    <code>
                      {x.package}
                      {x.version ? ` · ${x.version}` : ""}
                    </code>
                  </div>
                  {x.installed ? (
                    <>
                      <span className="pill ok">Installed</span>
                      <button className="btn sm danger" disabled={running} onClick={() => (setConfirm({ label: x.label, package: x.package }), setSel(null))}>
                        Remove
                      </button>
                    </>
                  ) : (
                    <button className="btn primary sm" disabled={running} onClick={() => (install(`Installing ${x.label}`, [x.package]), setSel(null))}>
                      Install
                    </button>
                  )}
                </div>
              ))}
            </div>
          )}
          {sel.variants.length > 0 && (
            <div className="variant-list">
              <div className="muted small">Versions — you can have several installed side by side.</div>
              {sel.package && !sel.variants.some((v) => v.package === sel.package) && (
                <div className="variant-row">
                  <div className="grow">
                    <b>Latest available</b>
                    <code>{sel.package}</code>
                  </div>
                  {sel.installed && sel.version && !sel.variants.some((v) => v.installed) ? (
                    <span className="pill ok">Installed · {sel.version}</span>
                  ) : (
                    <button className="btn sm" disabled={running} onClick={() => (install(`Installing ${sel.label}`, [sel.package]), setSel(null))}>
                      Install
                    </button>
                  )}
                </div>
              )}
              {sel.variants.map((v) => (
                <div key={v.package} className={`variant-row ${v.available ? "" : "na"}`}>
                  <div className="grow">
                    <b>{v.label}</b>
                    <code>
                      {v.package}
                      {v.version ? ` · ${v.version}` : ""}
                    </code>
                  </div>
                  {v.installed ? (
                    <>
                      <span className="pill ok">Installed</span>
                      <button className="btn sm danger" disabled={running} onClick={() => (setConfirm({ label: v.label, package: v.package }), setSel(null))}>
                        Remove
                      </button>
                    </>
                  ) : v.available ? (
                    <button className="btn primary sm" disabled={running} onClick={() => (install(`Installing ${v.label}`, [v.package]), setSel(null))}>
                      Install
                    </button>
                  ) : (
                    <span className="muted small">Not in this server's repositories</span>
                  )}
                </div>
              ))}
            </div>
          )}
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
            This uninstalls the <code>{confirm.package}</code> package with {cat?.pm}. Its service will stop. Data folders such as databases are usually kept by the package manager, but back up anything important first.
          </p>
        </Modal>
      )}
    </div>
  );
}
