import { certOfSite, certState, daysText } from "../../lib/certs.ts";
import { openWebsiteWorkspace } from "../../lib/related.ts";
import { upstreamPort } from "../../lib/pm2.ts";
import type { Cert, Site } from "../../types/manage.ts";
import { Group, Row, Switch, type Ctx } from "./parts.tsx";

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
  onToggle: (site: Site) => void;
  onSecure: (site: Site) => void;
  /** put the project on a domain */
  onDomain: () => void;
}

export const siteName = (s: Site) => s.domains[0] || s.name;

export const siteUrl = (s: Site) => (s.domains[0] ? `${s.ssl ? "https" : "http"}://${s.domains[0]}` : "");

/** The tone of a website's HTTPS: a certificate that is gone or about to be needs attention. */
export function httpsPill(site: Site, certs: Cert[]): { tone: "" | "ok" | "warn" | "bad"; label: string; title: string } {
  if (!site.ssl) return { tone: "", label: "HTTP only", title: "" };
  const c = certOfSite(site, certs);
  const st = c ? certState(c) : null;
  const title = c ? `${c.issuer}, ${daysText(c)}` : "";
  if (st === "expired") return { tone: "bad", label: "Certificate expired", title };
  if (st === "expiring") return { tone: "warn", label: `Expires in ${c?.daysLeft} days`, title };
  return { tone: "ok", label: "HTTPS", title };
}

/** The website part of a project: where it is served, whether it is on, its certificate and its web server settings. */
export function WebsiteGroup({ ctx, web }: { ctx: Ctx; web: Web }) {
  const s = web.site;
  if (!s) {
    return (
      <Group title="Website" note="The code is on this server, but no domain points at it yet.">
        <Row name="Domain" help="Add a domain, and the web server forwards it here.">
          <button className="btn sm" disabled={!web.canHost || ctx.busy} onClick={web.onDomain} title={web.canHost ? "" : "Install Nginx or Apache first"}>
            Put it on a domain…
          </button>
        </Row>
      </Group>
    );
  }
  const https = httpsPill(s, web.certs);
  const port = upstreamPort(s.upstream);
  return (
    <Group title="Website">
      <Row name="Address" help={s.domains.length > 1 ? `Also ${s.domains.slice(1).join(", ")}` : undefined}>
        <span className="mono dp-ro">{siteUrl(s) || s.name}</span>
      </Row>
      <Row name="Status" help={s.enabled ? "Visitors reach this website." : "Turned off. Visitors get no answer from it."}>
        {s.canToggle ? <Switch on={s.enabled} onChange={() => web.onToggle(s)} label={s.enabled ? "Turn this website off" : "Turn this website on"} disabled={web.toggling} /> : <span className="pill ok">Live</span>}
      </Row>
      <Row name="HTTPS" help={https.title || undefined}>
        <span className="dp-actions">
          <span className={`pill ${https.tone}`}>{https.label}</span>
          {s.enabled && (
            <button className="btn sm" disabled={ctx.busy} onClick={() => web.onSecure(s)}>
              {s.ssl ? "Certificates" : "Add HTTPS"}
            </button>
          )}
        </span>
      </Row>
      <Row name="Type" help={s.kind === "proxy" && port ? `Forwards to port ${port}` : s.root || undefined}>
        <span>{KIND_LABEL[s.kind] ?? s.kind}</span>
      </Row>
      <Row name="Web server" help={s.file}>
        <span className="dp-actions">
          <span className="mono dp-ro">{s.server === "nginx" ? "Nginx" : "Apache"}</span>
          <button className="btn sm" onClick={() => ctx.openApp("editor", { path: s.file })} title={ctx.elevated ? "" : "Turn Sudo on in the top bar to save changes"}>
            Config
          </button>
          <button className="btn sm" onClick={() => openWebsiteWorkspace(s, ctx.openApp)} title={s.logs?.length ? "Open this configuration beside its logs" : "Open this configuration beside the shared web service journal"}>
            {s.logs?.length ? "Config & logs" : "Config & service logs"}
          </button>
        </span>
      </Row>
    </Group>
  );
}
