import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import AddHttps from "./AddHttps.tsx";
import { certOfSite, certState, daysText } from "../lib/certs.ts";
import { cleanSpec, defaultSpec, specProblem, upstreamPort } from "../lib/pm2.ts";
import { openWebsiteWorkspace } from "../lib/related.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Cert, NewSite as NewSiteReq, Site, SiteKind, Sites as SitesInfo } from "../types/manage.ts";
import type { AppSpec } from "../types/ops.ts";
import AppSpecForm from "./AppSpecForm.tsx";

const KINDS: [SiteKind, string, string][] = [
  ["static", "Static site", "HTML, CSS and JS files"],
  ["php", "PHP", "Laravel, WordPress, plain PHP"],
  ["proxy", "Node app", "Run with PM2, or proxy any local port"],
];
const KIND_LABEL: Record<string, string> = { php: "PHP", proxy: "App proxy", static: "Static", other: "Custom" };

const repoName = (url: string) =>
  (url.trim().replace(/\/+$/, "").split(/[/:]/).pop() || "").replace(/\.git$/, "").toLowerCase().replace(/[^a-z0-9_-]+/g, "-");

function SiteIcon({ site }: { site: Site }) {
  const tint = site.kind === "php" ? "php" : site.kind === "proxy" ? "nodejs" : site.server === "nginx" ? "nginx" : "apache";
  return <BrandIcon id={tint} size={44} />;
}

interface NewSiteProps {
  info: SitesInfo;
  /** start from an app that already runs on this port */
  initial?: { name?: string; port?: number } | null;
  onClose: () => void;
  onCreate: (site: NewSiteReq) => void;
}

interface SiteForm {
  server: "nginx" | "apache";
  name: string;
  domain: string;
  kind: SiteKind;
  repo: string;
  branch: string;
  subdir: string;
  port: string;
}

function NewSite({ info, initial, onClose, onCreate }: NewSiteProps) {
  const servers = info.servers.filter((s) => s.name === "nginx" || s.name === "apache");
  const hasGit = info.tools.includes("git");
  const [mode, setMode] = useState<"git" | "blank">(initial ? "blank" : hasGit ? "git" : "blank");
  const [f, setF] = useState<SiteForm>({
    server: servers[0]?.name === "apache" ? "apache" : "nginx",
    name: initial?.name ?? "",
    domain: "",
    kind: initial ? "proxy" : "static",
    repo: "",
    branch: "",
    subdir: "",
    port: String(initial?.port ?? 3000),
  });
  // A Node app is deployed by PM2 from a repository. With PM2 off the site only forwards to a port something else serves.
  const [pm2, setPm2] = useState(!initial);
  const [installRuntime, setInstallRuntime] = useState(true);
  const [spec, setSpec] = useState<AppSpec>(defaultSpec());
  const [touched, setTouched] = useState(!!initial);
  const node = f.kind === "proxy" && pm2;
  const gitMode = node || (f.kind !== "proxy" && mode === "git");
  const set = <K extends keyof SiteForm>(k: K, v: SiteForm[K]) => setF((p) => ({ ...p, [k]: v }));

  const onRepo = (v: string) =>
    setF((p) => {
      const n = repoName(v);
      return { ...p, repo: v, name: touched ? p.name : n, domain: p.domain || (n ? `${n}.test` : "") };
    });

  const nameOk = /^[A-Za-z0-9_-]+$/.test(f.name);
  const domainOk = /^[A-Za-z0-9*._-]+$/.test(f.domain.trim());
  const repoOk = !gitMode || /^(https:\/\/|http:\/\/|ssh:\/\/|git@)\S+$/.test(f.repo.trim());
  const portOk = f.kind !== "proxy" || (+f.port > 0 && +f.port < 65536);
  const appSpec = (): AppSpec => cleanSpec({ ...spec, name: f.name.trim(), port: +f.port });
  const appProblem = node ? specProblem(appSpec()) : null;
  const ok = nameOk && domainOk && repoOk && portOk && servers.length > 0 && (!gitMode || hasGit) && !appProblem;

  const submit = () =>
    onCreate({
      server: f.server,
      name: f.name.trim(),
      domain: f.domain.trim(),
      kind: f.kind,
      repo: gitMode ? f.repo.trim() : null,
      branch: gitMode && f.branch.trim() ? f.branch.trim() : null,
      subdir: f.kind === "proxy" ? null : f.subdir.trim() || null,
      port: f.kind === "proxy" ? +f.port : null,
      app: node ? appSpec() : null,
      installRuntime: node ? installRuntime : undefined,
    });

  return (
    <Modal
      title="New website"
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={submit}>
            {node ? "Clone & deploy" : gitMode ? "Clone & create" : "Create website"}
          </button>
        </>
      }
    >
      {f.kind !== "proxy" && (
        <div className="seg" style={{ alignSelf: "flex-start", marginBottom: 14 }}>
          <button className={mode === "git" ? "on" : ""} onClick={() => setMode("git")}>
            From Git
          </button>
          <button className={mode === "blank" ? "on" : ""} onClick={() => setMode("blank")}>
            Blank site
          </button>
        </div>
      )}

      {gitMode && !hasGit && (
        <div className="error-box">
          Git is not installed on this server. Install it from Packages, then come back.
        </div>
      )}

      <div className="form-grid">
        {gitMode && (
          <>
            <label className="field span2">
              <span>Repository URL</span>
              <input autoFocus placeholder="https://github.com/you/project.git" value={f.repo} onChange={(e) => onRepo(e.target.value)} />
              {f.repo && !repoOk && <em>Use an https://, ssh:// or git@ address.</em>}
            </label>
            <label className="field">
              <span>Branch (optional)</span>
              <input placeholder="default branch" value={f.branch} onChange={(e) => set("branch", e.target.value)} />
            </label>
            <div />
          </>
        )}
        <label className="field">
          <span>Site name</span>
          <input
            placeholder="my-site"
            value={f.name}
            onChange={(e) => (setTouched(true), set("name", e.target.value))}
            autoFocus={!gitMode}
          />
          <em>Folder: /var/www/{f.name || "name"}</em>
        </label>
        <label className="field">
          <span>Domain</span>
          <input placeholder="example.com" value={f.domain} onChange={(e) => set("domain", e.target.value)} />
        </label>

        <div className="field span2">
          <span>Type</span>
          <div className="kind-row">
            {KINDS.map(([k, t, d]) => (
              <button key={k} type="button" className={`kind ${f.kind === k ? "on" : ""}`} onClick={() => set("kind", k)}>
                <b>{t}</b>
                <small>{d}</small>
              </button>
            ))}
          </div>
        </div>

        {f.kind === "proxy" ? (
          <label className="field">
            <span>App port</span>
            <input value={f.port} inputMode="numeric" onChange={(e) => set("port", e.target.value.replace(/\D/g, ""))} />
            <em>{node ? "The app is given this as PORT, and the domain forwards to it." : `Forwards the domain to 127.0.0.1:${f.port || "…"}`}</em>
          </label>
        ) : (
          <label className="field">
            <span>Public folder (optional)</span>
            <input placeholder={f.kind === "php" ? "public" : "dist"} value={f.subdir} onChange={(e) => set("subdir", e.target.value)} />
            <em>Served from a sub-folder, e.g. Laravel’s public</em>
          </label>
        )}
        {servers.length > 1 ? (
          <label className="field">
            <span>Web server</span>
            <select value={f.server} onChange={(e) => set("server", e.target.value === "apache" ? "apache" : "nginx")}>
              {servers.map((s) => (
                <option key={s.name} value={s.name}>
                  {s.name === "nginx" ? "Nginx" : "Apache"}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <div />
        )}
      </div>

      {f.kind === "proxy" && (
        <div className="form-grid" style={{ marginTop: 14 }}>
          <div className="field span2">
            <span>Run the app with PM2</span>
            <div className="app-toggle">
              <button type="button" className={`switch ${pm2 ? "on" : ""}`} aria-pressed={pm2} aria-label="Run the app with PM2" onClick={() => setPm2(!pm2)}>
                <i />
              </button>
              <em>{pm2 ? "The repository is cloned, built and started, and kept running across crashes and reboots." : "Only the domain is set up. Something else must already serve the port."}</em>
            </div>
          </div>
        </div>
      )}

      {node && (
        <>
          <div className="form-grid" style={{ marginTop: 14 }}>
            <div className="field span2">
              <span>Install Node.js and PM2 if the server has none</span>
              <div className="app-toggle">
                <button type="button" className={`switch ${installRuntime ? "on" : ""}`} aria-pressed={installRuntime} aria-label="Install Node.js and PM2 if the server has none" onClick={() => setInstallRuntime(!installRuntime)}>
                  <i />
                </button>
                <em>{info.tools.includes("node") ? "Node.js was found. Only PM2 is installed when it is missing." : "Node.js was not found in the usual places. It is installed with the package manager of the server, using administrator rights."}</em>
              </div>
            </div>
          </div>
          <div style={{ marginTop: 14 }}>
            <AppSpecForm spec={spec} onChange={setSpec} hideNamePort />
          </div>
          {appProblem && f.name && <p className="muted small">{appProblem}</p>}
        </>
      )}
    </Modal>
  );
}

export default function Sites({ session, openApp, elevated, siteId, newSite, n }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [info, setInfo] = useState<SitesInfo | null>(null);
  const [error, setError] = useState("");
  const [q, setQ] = useState("");
  const [selectedSite, setSelectedSite] = useState(siteId);
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [certs, setCerts] = useState<Cert[]>([]);
  const [securing, setSecuring] = useState<Site | null>(null);
  const [prefill, setPrefill] = useState<{ name?: string; port?: number } | null>(null);

  const load = useCallback(async () => {
    try {
      setInfo(await api.sitesList(id));
      setError("");
      // Certificate details are a bonus: sites still list if the scan is not allowed.
      api.certsScan(id).then((r) => setCerts(r.certs)).catch(() => setCerts([]));
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    if (!siteId) return;
    setSelectedSite(siteId);
    setQ("");
  }, [siteId, n]);

  // The PM2 app opens this window with an app to put a domain in front of.
  useEffect(() => {
    if (!newSite) return;
    setPrefill(newSite);
    setAdding(true);
  }, [newSite, n]);

  const { job, running, start, dismiss } = useJob((ok: boolean) => {
    toast(ok ? "Done" : "That did not finish. See the details below.", ok ? "info" : "error");
    load();
  });

  const toggle = async (s: Site) => {
    setBusy(s.id);
    try {
      toast(await api.siteToggle(id, s.server, s.name, !s.enabled));
    } catch (e) {
      toast(errText(e), "error");
    }
    setBusy(null);
    load();
  };

  const create = (site: NewSiteReq) => {
    setAdding(false);
    start(`Creating ${site.name}`, (jid: string) => api.siteCreate(id, jid, site));
  };

  const sites = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (info?.sites || []).filter((s) => selectedSite ? s.id === selectedSite : !t || (s.name + s.domains.join(" ") + (s.root || "")).toLowerCase().includes(t));
  }, [info, q, selectedSite]);

  const webServers = info?.servers.filter((s) => s.name !== "caddy") || [];
  const live = (info?.sites || []).filter((s) => s.enabled).length;

  return (
    <div className="page sites">
      <div className="store-head">
        <div>
          <h2>Websites</h2>
          <span className="muted small">
            {info ? `${live} live · ${(info.sites.length || 0) - live} off` : "Looking for websites…"}
            {webServers.map((s) => (
              <span key={s.name} className="srv">
                <i className={`dot ${s.state === "active" ? "ok" : "bad"}`} />
                {s.name === "nginx" ? "Nginx" : "Apache"} {s.state}
              </span>
            ))}
          </span>
        </div>
        <div className="head-actions">
          {selectedSite && <button className="btn" onClick={() => setSelectedSite(undefined)}>All websites</button>}
          <div className="search-wrap">
            <UiIcon name="search" size={14} />
            <input className="search" placeholder="Search websites" value={q} onChange={(e) => { setSelectedSite(undefined); setQ(e.target.value); }} />
          </div>
          <button className="btn primary" disabled={!info || webServers.length === 0} onClick={() => (setPrefill(null), setAdding(true))}>
            <UiIcon name="plus" size={14} stroke={2.2} /> New website
          </button>
        </div>
      </div>

      {error && <div className="error-box">{error}</div>}

      {info && webServers.length === 0 && (
        <div className="empty-state">
          <BrandIcon id="nginx" size={64} />
          <h3>No web server yet</h3>
          <p className="muted">Install Nginx or Apache and your websites will show up here automatically.</p>
          <button className="btn primary" onClick={() => openApp("software")}>
            Open Packages
          </button>
        </div>
      )}

      {info && webServers.length > 0 && sites.length === 0 && (
        <div className="empty-state">
          <UiIcon name="websites" size={44} stroke={1.3} />
          <h3>{selectedSite ? "Website no longer found" : q ? "No matching websites" : "No websites configured"}</h3>
          <p className="muted">{selectedSite ? "Open all websites to see the current list." : q ? "Try a different search." : "Create one from a Git repository or start with a blank site."}</p>
          {!q && !selectedSite && (
            <button className="btn primary" onClick={() => (setPrefill(null), setAdding(true))}>
              New website
            </button>
          )}
        </div>
      )}

      <div className="site-grid">
        {sites.map((s) => (
          <div key={s.id} className={`site-card ${s.enabled ? "" : "off"}`}>
            <div className="site-top">
              <SiteIcon site={s} />
              <div className="site-id">
                <div className="site-domain">{s.domains[0] || s.name}</div>
                <div className="site-sub">
                  {s.name} · {s.server === "nginx" ? "Nginx" : "Apache"}
                </div>
              </div>
              {s.canToggle ? (
                <button
                  className={`switch ${s.enabled ? "on" : ""}`}
                  disabled={busy === s.id}
                  onClick={() => toggle(s)}
                  title={s.enabled ? "Turn this site off" : "Turn this site on"}
                >
                  <i />
                </button>
              ) : (
                <span className="pill ok">live</span>
              )}
            </div>

            <div className="site-tags">
              <span className="pill">{s.kind === "proxy" && s.upstream ? `Proxy → ${s.upstream.replace(/^https?:\/\//, "").replace(/\/$/, "")}` : KIND_LABEL[s.kind]}</span>
              {(() => {
                const c = s.ssl ? certOfSite(s, certs) : null;
                const st = c ? certState(c) : null;
                return (
                  <span className={`pill ${!s.ssl ? "" : st === "expired" ? "bad" : st === "expiring" ? "warn" : "ok"}`} title={c ? `${c.issuer}, ${daysText(c)}` : ""}>
                    <UiIcon name="lock" size={10} stroke={2.2} /> {!s.ssl ? "HTTP" : st === "expired" ? "HTTPS expired" : st === "expiring" ? `HTTPS · ${c?.daysLeft}d left` : "HTTPS"}
                  </span>
                );
              })()}
              {s.ports.length > 0 && <span className="pill">:{s.ports.join(", :")}</span>}
              {s.domains.length > 1 && <span className="pill">+{s.domains.length - 1} domain{s.domains.length > 2 ? "s" : ""}</span>}
            </div>

            <div className="site-root" title={s.root || s.file}>
              {s.root || s.file}
            </div>

            <div className="site-actions">
              {s.root && (
                <button className="btn sm" onClick={() => openApp("files", { startPath: s.root ?? undefined })}>
                  <UiIcon name="folder" size={13} /> Files
                </button>
              )}
              <button className="btn sm" onClick={() => openApp("editor", { path: s.file })} title={elevated ? "" : "Turn Sudo on in the top bar to save changes"}>
                <UiIcon name="doc" size={13} /> Config
              </button>
              <button className="btn sm" onClick={() => openWebsiteWorkspace(s, openApp)} title={s.logs?.length ? "Open this configuration beside its logs" : "Open this configuration beside the shared web service journal"}>
                <UiIcon name="logs" size={13} /> {s.logs?.length ? "Config & Logs" : "Config & Service Logs"}
              </button>
              {s.enabled && (
                <button className="btn sm" disabled={running} onClick={() => (s.ssl ? openApp("certificates") : setSecuring(s))}>
                  <UiIcon name="lock" size={13} /> {s.ssl ? "Certificate" : "Add HTTPS"}
                </button>
              )}
              <button className="btn sm" onClick={() => openApp("terminal", { cwd: s.root || "/var/www" })}>
                <UiIcon name="terminal" size={13} /> Terminal
              </button>
              <button className="btn sm" onClick={() => openApp("deploys", { deploy: { siteId: s.id, root: s.root ?? undefined, name: s.domains[0] || s.name, port: upstreamPort(s.upstream) ?? undefined } })} title="Deploy this site from Git, with automatic deploys and roll back">
                <UiIcon name="git" size={13} /> Deploy
              </button>
              {s.kind === "proxy" && (
                <button className="btn sm" onClick={() => openApp("pm2")} title="See the Node apps PM2 runs on this server">
                  <UiIcon name="services" size={13} /> Node apps
                </button>
              )}
            </div>
          </div>
        ))}
      </div>

      <JobPanel job={job} onDismiss={dismiss} />

      {securing && (
        <AddHttps
          id={id}
          site={securing}
          certs={certs}
          onClose={() => setSecuring(null)}
          onStart={(req) => {
            const name = securing.name;
            setSecuring(null);
            start(`Adding HTTPS to ${name}`, (jid: string) => api.siteHttps(id, jid, req));
          }}
        />
      )}

      {adding && info && (
        <NewSite
          info={info}
          initial={prefill}
          onClose={() => (setAdding(false), setPrefill(null))}
          onCreate={(site) => (setPrefill(null), create(site))}
        />
      )}
    </div>
  );
}
