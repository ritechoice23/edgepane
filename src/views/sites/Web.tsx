import { useState } from "react";
import { api, errText } from "../../api.ts";
import type { Preflight } from "../../types/manage.ts";
import { certOfSite, covers, certState, daysText } from "../../lib/certs.ts";
import { openWebsiteWorkspace } from "../../lib/related.ts";
import { copyText } from "../../lib/clipboard.ts";
import { isFreeName } from "../../lib/deploy.ts";
import { AccessRow } from "./FreeAddress.tsx";
import type { Cert, Site } from "../../types/manage.ts";
import { Group, Row, SUDO_HINT, Switch, adminRequired, type Ctx } from "./parts.tsx";

export const KIND_LABEL: Record<string, string> = { php: "PHP", proxy: "App on a port", static: "Static files", other: "Custom" };

/** What the window offers for the website of the selected project. */
export interface Web {
  /** the website this project is on; null when it has no domain yet */
  site: Site | null;
  certs: Cert[];
  /** a web server (Nginx or Apache) is installed, so a website can be made */
  canHost: boolean;
  /** the on/off switch of this website is working */
  toggling: boolean;
  onDelete: (site: Site) => void;
  onToggle: (site: Site) => void;
  onSecure: (site: Site) => void;
  /** put the project on a domain */
  onDomain: () => void;
  onCertificate: (site: Site) => void;
  changeDomain: (site: Site, domain: string, action: "primary" | "remove") => void;
  /** give the project a free address (a sslip.io name), open to one address or to anyone (null) */
  onFreeAddress: (ip: string, allowIp: string | null) => void;
  /** the website changed on the server: look again */
  onChanged: () => void;
}

export const siteName = (s: Site) => s.domains[0] || s.name;

export const siteUrl = (s: Site) => (s.domains[0] ? `${s.ssl ? "https" : "http"}://${s.domains[0]}` : "");

/** The tone of a website's HTTPS: a certificate that is gone or about to be needs attention. */
export function httpsPill(site: Site, certs: Cert[]): { tone: "" | "ok" | "warn" | "bad"; label: string; title: string } {
  if (!site.ssl) return { tone: "", label: "HTTP only", title: "" };
  const c = certOfSite(site, certs);
  const st = c ? certState(c) : null;
  const title = c ? `${c.issuer}, ${daysText(c)}` : "";
  if (!c) return { tone: "", label: "HTTPS configured", title: "Certificate details unavailable" };
  if (st === "expired") return { tone: "bad", label: "Certificate expired", title };
  if (st === "expiring") return { tone: "warn", label: `Expires in ${c?.daysLeft} days`, title };
  if (site.domains.some(domain => !c.domains.some(pattern => covers(pattern, domain)))) {
    return { tone: "bad", label: "Check coverage", title };
  }
  return { tone: "ok", label: "HTTPS", title };
}

type WebProps = { ctx: Ctx; web: Web };

function copyAddress(ctx: Ctx, url: string) {
  void copyText(url).then(ok => ok ? ctx.toast("Address copied") : ctx.toast("Could not copy address", "error"));
}

export function SiteSummary({ ctx, web, select }: WebProps & { select: (tab: "domains" | "runtime") => void }) {
  const s = web.site;
  const https = s && httpsPill(s, web.certs);
  return <Group title="Website">
    <Row name={s?.domains[0] || "No domain configured"} help={s && s.domains.length > 1 ? s.domains.slice(1).join(", ") : undefined}>
      <span className="dp-actions">
        {s && s.domains.every(isFreeName) ? <span className="pill warn" title="A free address: plain HTTP on a shared service. Add your own domain for HTTPS.">Preview · HTTP only</span> : https && <span className={`pill ${https.tone}`}>{https.label}</span>}
        {s?.enabled && s.domains[0] && !s.domains[0].includes("*") && <button className="btn sm" onClick={() => void api.siteOpen(s.domains[0], s.ssl).catch(e => ctx.toast(errText(e), "error"))}>Open site</button>}
        {s && siteUrl(s) && <button className="btn sm" onClick={() => copyAddress(ctx, siteUrl(s))}>Copy URL</button>}
        <button className="dp-link" onClick={() => select("domains")}>Manage domains</button>
      </span>
    </Row>
    {s && <Row name={s.enabled ? "Website enabled" : "Website disabled"} help={s.upstream || s.root}>
      <button className="dp-link" onClick={() => select("runtime")}>Runtime &amp; logs</button>
    </Row>}
  </Group>;
}

export function Domains({ ctx, web }: WebProps) {
  const s = web.site;
  // changing the web server needs administrator rights
  const blocked = adminRequired(ctx);
  const why = blocked ? SUDO_HINT : undefined;
  const [dns, setDns] = useState<Preflight | null>(null);
  const [checking, setChecking] = useState(false);
  const checkDns = async () => {
    if (!s) return;
    setChecking(true);
    try {
      setDns(await api.httpsPreflight(ctx.id, s.domains.filter(d => !d.includes("*"))));
    } catch (e) {
      setDns(null);
      ctx.toast(errText(e), "error");
    } finally { setChecking(false); }
  };
  if (!s) return <Group title="Domains">
    <Row name="No domain connected" help={web.canHost ? "Connect an address to this project." : "Install Nginx or Apache to connect a domain."}>
      {web.canHost ? <button className="btn primary" disabled={ctx.busy || blocked} title={why} onClick={web.onDomain}>Add domain</button>
        : <button className="btn" onClick={() => ctx.openApp("software")}>Open Packages</button>}
    </Row>
  </Group>;
  const cert = s.ssl ? certOfSite(s, web.certs) : null;
  const free = s.domains.length > 0 && s.domains.every(isFreeName);
  return <div className="dp-form">
    <Group title="Domains">
      {s.domains.map((domain, index) => {
        const status = httpsPill({ ...s, domains: [domain] }, web.certs);
        const mismatch = cert && !cert.domains.some(pattern => covers(pattern, domain));
        const url = (s.ssl ? "https://" : "http://") + domain;
        const ips = dns?.dns.find(entry => entry.domain === domain)?.ips;
        const label = index ? "Additional address" : "Main address";
        return <Row key={domain} name={domain} help={ips ? label + " / DNS " + (ips.join(", ") || "unresolved") : label}>
          <span className="dp-actions">
            <span className={`pill ${mismatch ? "bad" : status.tone}`}>{mismatch ? "Certificate mismatch" : status.label}</span>
            <button className="btn sm" onClick={() => copyAddress(ctx, url)}>Copy URL</button>
            {index > 0 && <>
              <button className="btn sm" disabled={ctx.busy || blocked} title={why} onClick={() => web.changeDomain(s, domain, "primary")}>Make primary</button>
              <button className="btn sm ghost" disabled={ctx.busy || blocked} title={why} onClick={() => web.changeDomain(s, domain, "remove")}>Remove</button>
            </>}
          </span>
        </Row>;
      })}
      {!!s.domains.length && <Row name="Additional domain" help="Serve this website at another address.">
        <button className="btn sm primary" disabled={ctx.busy || web.toggling || blocked} title={why} onClick={web.onDomain}>Add domain</button>
      </Row>}
      {s.domains.some(d => !d.includes("*")) && <Row name="DNS records" help="Look up addresses from the connected server. Proxies and CDNs may show different IPs.">
        <button className="btn sm" disabled={checking} onClick={checkDns}>{checking ? "Checking..." : "Check DNS"}</button>
      </Row>}
      {(s.domains.some(isFreeName) || !!s.access) && <AccessRow ctx={ctx} site={s} onChanged={web.onChanged} />}
      <Row name={s.domains.length ? "Advanced routing" : "No domain configured"}
        help={s.server === "nginx" ? "Edit server_name in this site's configuration." : "Edit ServerName and ServerAlias in this site's configuration."}>
        <button className="btn sm" onClick={() => ctx.openApp("editor", { path: s.file })}>Edit configuration</button>
      </Row>
    </Group>
    <Group title="HTTPS & certificates">
      {s.enabled && s.ssl && <Row name="Update certificate coverage" help="Review all hostnames before replacing this certificate.">
        <button className="btn sm" disabled={ctx.busy || blocked} title={why} onClick={() => web.onCertificate(s)}>Update HTTPS</button>
      </Row>}
      <Row name={cert?.issuer || (s.ssl ? "HTTPS configured" : "HTTP only")}
        help={free ? "Free addresses are HTTP only. Add your own domain for HTTPS." : !s.enabled ? "Enable the website before setting up HTTPS." : cert ? daysText(cert) : s.ssl ? "Certificate details unavailable." : "Protect traffic with a TLS certificate."}>
        {(s.enabled || s.ssl) && !free && <button className="btn sm" disabled={ctx.busy || blocked} title={why} onClick={() => web.onSecure(s)}>
          {s.ssl ? "Manage certificates" : "Add HTTPS"}
        </button>}
      </Row>
    </Group>
  </div>;
}

export function DeleteWebsite({ ctx, web }: WebProps) {
  const site = web.site;
  if (!site) return null;
  return <Row name="Delete website" help="Remove this site's web server configuration. Keep files, data and deployment settings.">
    <button className="btn sm danger" disabled={ctx.busy || web.toggling || adminRequired(ctx)} title={adminRequired(ctx) ? SUDO_HINT : undefined} onClick={() => web.onDelete(site)}>Delete website</button>
  </Row>;
}

export function WebServer({ ctx, web }: WebProps) {
  const s = web.site;
  if (!s) return null;
  return (
    <Group title="Web server">
      <Row name="Website enabled" help={s.enabled ? "Turning this off stops visitor access." : "Visitor access is disabled."}>
        {s.canToggle ? <Switch on={s.enabled} onChange={() => web.onToggle(s)} label="Website enabled" disabled={web.toggling || ctx.busy || adminRequired(ctx)} /> : <span>{s.enabled ? "On" : "Off"}</span>}
      </Row>
      <Row name="Routing" help={s.upstream || s.root}>
        <span>{KIND_LABEL[s.kind] ?? s.kind}</span>
      </Row>
      <Row name="Configuration" help={s.file}>
        <span className="dp-actions">
          <span className="mono dp-ro">{s.server === "nginx" ? "Nginx" : "Apache"}</span>
          <button className="btn sm" onClick={() => ctx.openApp("editor", { path: s.file })} title={ctx.elevated ? "" : "Turn Sudo on in the top bar to save changes"}>
            Edit config
          </button>
          <button className="btn sm" onClick={() => openWebsiteWorkspace(s, ctx.openApp)} title={s.logs?.length ? "Open this configuration beside its logs" : "Open this configuration beside the shared web service journal"}>
            {s.logs?.length ? "Config & logs" : "Config & service logs"}
          </button>
        </span>
      </Row>
    </Group>
  );
}
