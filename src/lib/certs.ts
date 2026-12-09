// Helpers for reading certificate scans (see certs.rs) in the UI.
import type { Cert, Site } from "../types/manage.ts";

export type CertState = "valid" | "expiring" | "expired";

export const WARN_DAYS = 14;

export function certState(c: Pick<Cert, "daysLeft">): CertState {
  if (c.daysLeft < 0) return "expired";
  return c.daysLeft <= WARN_DAYS ? "expiring" : "valid";
}

export function daysText(c: Pick<Cert, "daysLeft">) {
  const d = c.daysLeft;
  if (d < 0) return `expired ${-d} day${d === -1 ? "" : "s"} ago`;
  if (d === 0) return "expires today";
  return `expires in ${d} day${d === 1 ? "" : "s"}`;
}

/** Does a certificate name (possibly "*.example.com") cover this domain? */
export function covers(pattern: string, domain: string) {
  const p = pattern.toLowerCase();
  const d = domain.toLowerCase();
  if (p === d) return true;
  if (p.startsWith("*.")) {
    const rest = d.slice(d.indexOf(".") + 1);
    return d.includes(".") && rest === p.slice(2);
  }
  return false;
}

export const coversAll = (cert: Pick<Cert, "domains">, domains: string[]) => domains.length > 0 && domains.every((d) => cert.domains.some((p) => covers(p, d)));

/** The certificate a site's config actually points at, if the scan found it. */
export function certOfSite<C extends Pick<Cert, "path" | "paths">>(site: Pick<Site, "cert">, certs: C[]): C | null {
  const file = site.cert;
  if (!file) return null;
  return certs.find((c) => c.path === file || c.paths.includes(file)) || null;
}

/** Certificates that could serve all of these domains (for "use an existing certificate"). */
export const reusable = (certs: Cert[], domains: string[]) => certs.filter((c) => c.kind === "letsencrypt" && c.name && certState(c) !== "expired" && coversAll(c, domains));

/** Sites (from sitesList) that use a certificate. */
export const sitesUsing = <S extends Pick<Site, "ssl" | "cert">>(cert: Pick<Cert, "path" | "paths">, sites: S[]) => sites.filter((s) => s.ssl && s.cert && (s.cert === cert.path || cert.paths.includes(s.cert)));

export const KIND_LABEL: Record<string, string> = { letsencrypt: "Let's Encrypt", "self-signed": "Self-signed", custom: "Custom", caddy: "Caddy", "acme.sh": "acme.sh" };
