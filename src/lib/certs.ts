// Helpers for reading certificate scans (see certs.rs) in the UI.

export const WARN_DAYS = 14;

/** "valid" | "expiring" | "expired" */
export function certState(c) {
  if (c.daysLeft < 0) return "expired";
  return c.daysLeft <= WARN_DAYS ? "expiring" : "valid";
}

export function daysText(c) {
  const d = c.daysLeft;
  if (d < 0) return `expired ${-d} day${d === -1 ? "" : "s"} ago`;
  if (d === 0) return "expires today";
  return `expires in ${d} day${d === 1 ? "" : "s"}`;
}

/** Does a certificate name (possibly "*.example.com") cover this domain? */
export function covers(pattern, domain) {
  const p = pattern.toLowerCase();
  const d = domain.toLowerCase();
  if (p === d) return true;
  if (p.startsWith("*.")) {
    const rest = d.slice(d.indexOf(".") + 1);
    return d.includes(".") && rest === p.slice(2);
  }
  return false;
}

export const coversAll = (cert, domains) => domains.length > 0 && domains.every((d) => cert.domains.some((p) => covers(p, d)));

/** The certificate a site's config actually points at, if the scan found it. */
export function certOfSite(site, certs) {
  if (!site.cert) return null;
  return certs.find((c) => c.path === site.cert || c.paths.includes(site.cert)) || null;
}

/** Certificates that could serve all of these domains (for "use an existing certificate"). */
export const reusable = (certs, domains) => certs.filter((c) => c.kind === "letsencrypt" && c.name && certState(c) !== "expired" && coversAll(c, domains));

/** Sites (from sitesList) that use a certificate. */
export const sitesUsing = (cert, sites) => sites.filter((s) => s.ssl && s.cert && (s.cert === cert.path || cert.paths.includes(s.cert)));

export const KIND_LABEL = { letsencrypt: "Let's Encrypt", "self-signed": "Self-signed", custom: "Custom", caddy: "Caddy", "acme.sh": "acme.sh" };
