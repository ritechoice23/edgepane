import { useState } from "react";
import Modal from "../../components/Modal.tsx";
import { PROJECTS_ROOT } from "../../lib/deploy.ts";
import type { NewSite, SiteKind, Sites as SitesInfo } from "../../types/manage.ts";

const KINDS: [SiteKind, string, string][] = [
  ["static", "Static site", "HTML, CSS and JS files"],
  ["php", "PHP", "Laravel, WordPress, plain PHP"],
  ["proxy", "App on a port", "Node, Python, Go or anything that listens on a port"],
];

/** What a website starts from when the project already exists on the server. */
export interface Prefill {
  name?: string;
  port?: number;
  /** a folder that is already on the server */
  root?: string;
  /** the sub-folder served, such as public or dist */
  subdir?: string;
  kind?: SiteKind;
}

interface Props {
  info: SitesInfo;
  initial?: Prefill | null;
  onClose: () => void;
  onCreate: (site: NewSite) => void;
}

/** Add a domain: for a blank site, or in front of a project that is already on the server. */
export default function NewWebsite({ info, initial, onClose, onCreate }: Props) {
  const servers = info.servers.filter((s) => s.name === "nginx" || s.name === "apache");
  const existing = !!initial?.root;
  const [server, setServer] = useState<"nginx" | "apache">(servers[0]?.name === "apache" ? "apache" : "nginx");
  const [name, setName] = useState(initial?.name ?? "");
  const [domain, setDomain] = useState("");
  const [kind, setKind] = useState<SiteKind>(initial?.kind ?? (initial?.port ? "proxy" : "static"));
  const [subdir, setSubdir] = useState(initial?.subdir ?? "");
  const [port, setPort] = useState(String(initial?.port ?? 3000));

  const nameOk = /^[A-Za-z0-9_-]+$/.test(name);
  const domainOk = /^[A-Za-z0-9*._-]+$/.test(domain.trim());
  const portOk = kind !== "proxy" || (+port > 0 && +port < 65536);
  const subdirOk = /^[A-Za-z0-9_./-]*$/.test(subdir) && !subdir.includes("..");
  const ok = nameOk && domainOk && portOk && subdirOk && servers.length > 0;
  // a folder that is already there is served as it is; only a website of files can use one
  const folderKinds = KINDS.filter(([k]) => !existing || k !== "proxy");

  const submit = () =>
    onCreate({
      server,
      name: name.trim(),
      domain: domain.trim(),
      kind,
      subdir: kind === "proxy" ? null : subdir.trim() || null,
      port: kind === "proxy" ? +port : null,
      root: existing && kind !== "proxy" ? initial!.root : null,
    });

  return (
    <Modal
      title={initial ? "Put it on a domain" : "New website"}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={submit}>
            {initial ? "Add the domain" : "Create website"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field">
          <span>Site name</span>
          <input placeholder="my-site" value={name} onChange={(e) => setName(e.target.value)} autoFocus={!name} />
          <em>{existing ? `Serves ${initial!.root}` : kind === "proxy" ? "Names the web server's config file" : `Folder: ${PROJECTS_ROOT}/${name || "name"}`}</em>
        </label>
        <label className="field">
          <span>Domain</span>
          <input placeholder="example.com" value={domain} onChange={(e) => setDomain(e.target.value)} autoFocus={!!name} />
        </label>

        <div className="field span2">
          <span>Type</span>
          <div className="kind-row">
            {folderKinds.map(([k, t, d]) => (
              <button key={k} type="button" className={`kind ${kind === k ? "on" : ""}`} onClick={() => setKind(k)}>
                <b>{t}</b>
                <small>{d}</small>
              </button>
            ))}
          </div>
        </div>

        {kind === "proxy" ? (
          <label className="field">
            <span>App port</span>
            <input value={port} inputMode="numeric" onChange={(e) => setPort(e.target.value.replace(/\D/g, ""))} />
            <em>{`Forwards the domain to 127.0.0.1:${port || "…"}`}</em>
          </label>
        ) : (
          <label className="field">
            <span>Public folder (optional)</span>
            <input placeholder={kind === "php" ? "public" : "dist"} value={subdir} onChange={(e) => setSubdir(e.target.value)} />
            <em>{subdirOk ? "Served from a sub-folder, e.g. Laravel’s public" : "Use letters, numbers and / only."}</em>
          </label>
        )}
        {servers.length > 1 ? (
          <label className="field">
            <span>Web server</span>
            <select value={server} onChange={(e) => setServer(e.target.value === "apache" ? "apache" : "nginx")}>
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
    </Modal>
  );
}
