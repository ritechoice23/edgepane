import { useState } from "react";
import Modal from "../../components/Modal.tsx";
import { domainDefaults, type DomainTarget } from "../../lib/domainTarget.ts";
import { PROJECTS_ROOT } from "../../lib/deploy.ts";
import type { NewSite, SiteKind, Sites as SitesInfo } from "../../types/manage.ts";

const KINDS: [SiteKind, string, string][] = [
  ["static", "Static site", "HTML, CSS and JS files"],
  ["php", "PHP", "Laravel, WordPress, plain PHP"],
  ["proxy", "App on a port", "Node, Python, Go or anything that listens on a port"],
];

export function domainInput(value: string, info: SitesInfo) {
  const domain = value.trim().toLowerCase().replace(/\.$/, "");
  const duplicate = info.sites.some(site => site.domains.some(d => d.toLowerCase().replace(/\.$/, "") === domain));
  const valid = domain.length < 254 && domain.split(".").every((part, i) =>
    (part === "*" && i === 0 && domain.includes(".")) || /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(part));
  return { domain, duplicate, valid };
}

interface Props {
  info: SitesInfo;
  initial: DomainTarget | null;
  onClose: () => void;
  onCreate: (site: NewSite) => void;
}

export default function NewWebsite(props: Props) {
  return props.initial
    ? <ConnectDomain {...props} initial={props.initial} />
    : <BlankWebsite {...props} />;
}

function ConnectDomain({ info, initial, onClose, onCreate }: Props & { initial: DomainTarget }) {
  const [value, setValue] = useState("");
  const [choice, setChoice] = useState<NewSite["server"]>();
  const [manualPort, setManualPort] = useState("");
  const { name, preferred, servers, port } = domainDefaults(initial, info);
  const server = preferred ?? choice;
  const { domain, duplicate, valid } = domainInput(value, info);
  const proxy = initial.kind === "proxy";
  const targetPort = port ?? Number(manualPort);
  const ok = server && valid && !duplicate && (!proxy || (Number.isInteger(targetPort) && targetPort > 0 && targetPort <= 65535));
  const submit = () => {
    if (!ok || !server) return;
    onCreate({
      name, domain, server, kind: initial.kind, deploymentId: proxy && !port ? undefined : initial.deploymentId,
      port: proxy ? targetPort : null,
      root: proxy ? null : initial.root,
      subdir: proxy ? null : initial.subdir || null,
    });
  };

  return (
    <Modal title="Add domain" onClose={onClose} form footer={<>
      <button className="btn" onClick={onClose}>Cancel</button>
      <button className="btn primary" disabled={!ok} onClick={submit}>Add domain</button>
    </>}>
      <p className="dp-lead">Connect a domain to <strong>{initial.name}</strong>.</p>
      <div className="form-grid" onKeyDown={e => {
        if (e.key === "Enter" && e.target instanceof HTMLInputElement && !e.nativeEvent.isComposing) {
          e.preventDefault();
          e.stopPropagation();
          submit();
        }
      }}>
        <label className="field span2">
          <span>Domain</span>
          <input autoFocus autoCapitalize="off" spellCheck={false} placeholder="example.com" value={value}
            onChange={e => setValue(e.target.value)} aria-invalid={!!value && (!valid || duplicate)} />
          {duplicate ? <em role="alert">This domain is already configured on this server.</em>
            : value && !valid ? <em>Enter the hostname without a protocol, port or path.</em> : null}
        </label>
        {proxy && !port && <label className="field span2">
          <span>App port</span>
          <input inputMode="numeric" value={manualPort} onChange={e => setManualPort(e.target.value.replace(/\D/g, ""))} />
          <em>No listening port was detected. Enter the app's port from 1 to 65535.</em>
        </label>}
        {!preferred && (servers.length ? <label className="field span2">
          <span>Which web server handles this domain?</span>
          <select value={choice ?? ""} onChange={e => setChoice(e.target.value as NewSite["server"])}>
            <option value="" disabled>Select a web server</option>
            {servers.map(s => <option key={s} value={s}>{s === "nginx" ? "Nginx" : "Apache"}</option>)}
          </select>
        </label> : <p className="span2">Install Nginx or Apache before connecting a domain.</p>)}
      </div>
    </Modal>
  );
}

function BlankWebsite({ info, onClose, onCreate }: Props) {
  const servers = info.servers.filter((s) => s.name === "nginx" || s.name === "apache");
  const [server, setServer] = useState<"nginx" | "apache">(servers[0]?.name === "apache" ? "apache" : "nginx");
  const [name, setName] = useState("");
  const [domain, setDomain] = useState("");
  const [kind, setKind] = useState<SiteKind>("static");
  const [subdir, setSubdir] = useState("");
  const [port, setPort] = useState("3000");

  const nameOk = /^[A-Za-z0-9_-]+$/.test(name);
  // the same check as connecting a domain to a project: a real hostname, and not one this server already has
  const { domain: cleanDomain, duplicate, valid: domainValid } = domainInput(domain, info);
  const domainOk = domainValid && !duplicate;
  const portOk = kind !== "proxy" || (+port > 0 && +port < 65536);
  const subdirOk = /^[A-Za-z0-9_./-]*$/.test(subdir) && !subdir.includes("..");
  const ok = nameOk && domainOk && portOk && subdirOk && servers.length > 0;
  const submit = () =>
    onCreate({
      server,
      name: name.trim(),
      domain: cleanDomain,
      kind,
      subdir: kind === "proxy" ? null : subdir.trim() || null,
      port: kind === "proxy" ? +port : null,
      root: null,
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
            Create website
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field">
          <span>Site name</span>
          <input placeholder="my-site" value={name} onChange={(e) => setName(e.target.value)} autoFocus={!name} />
          <em>{kind === "proxy" ? "Names the web server's config file" : `Folder: ${PROJECTS_ROOT}/${name || "name"}`}</em>
        </label>
        <label className="field">
          <span>Domain</span>
          <input placeholder="example.com" value={domain} onChange={(e) => setDomain(e.target.value)} autoFocus={!!name} aria-invalid={!!domain && !domainOk} />
          {duplicate ? <em role="alert">This domain is already configured on this server.</em>
            : domain && !domainValid ? <em>Enter the hostname without a protocol, port or path.</em> : null}
        </label>

        <div className="field span2">
          <span>Type</span>
          <div className="kind-row">
            {KINDS.map(([k, t, d]) => (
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
