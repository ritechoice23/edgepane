import { useEffect, useMemo, useState } from "react";
import { api } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { reusable } from "../lib/certs.ts";
import type { Cert, HttpsMethod, HttpsReq, Preflight, Site } from "../types/manage.ts";

const METHODS: ReadonlyArray<readonly [HttpsMethod, string, string]> = [
  ["letsencrypt", "Let's Encrypt", "Free, trusted by browsers, renews itself"],
  ["existing", "Existing certificate", "One already on this server covers these domains"],
  ["custom", "My own certificate", "Paste a certificate you bought or were given"],
  ["selfsigned", "Self-signed", "For testing or internal use; browsers will warn"],
];

const valid = (d: string) => /^[A-Za-z0-9._*-]+$/.test(d) && d !== "_";

export interface AddHttpsProps {
  id: string;
  site: Site;
  certs: Cert[];
  onClose: () => void;
  onStart: (req: HttpsReq) => void;
}

/** Put HTTPS on one website. `onStart(request)` begins the job. */
export default function AddHttps({ id, site, certs, onClose, onStart }: AddHttpsProps) {
  const domains = useMemo(() => site.domains.filter(valid), [site]);
  const [picked, setPicked] = useState(domains);
  const matches = useMemo(() => reusable(certs, picked), [certs, picked]);
  const options = METHODS.filter(([k]) => k !== "existing" || matches.length > 0);
  const [method, setMethod] = useState<HttpsMethod>("letsencrypt");
  const [email, setEmail] = useState("");
  const [agree, setAgree] = useState(false);
  const [redirect, setRedirect] = useState(true);
  const [cert, setCert] = useState("");
  const [key, setKey] = useState("");
  const [chain, setChain] = useState("");
  const [existing, setExisting] = useState("");
  const [pf, setPf] = useState<Preflight | null>(null);

  const eff: HttpsMethod = options.some(([k]) => k === method) ? method : "letsencrypt";
  const real = picked.filter((d) => !d.includes("*"));
  const realKey = real.join(",");

  useEffect(() => {
    if (eff !== "letsencrypt" || real.length === 0) {
      setPf(null);
      return;
    }
    let live = true;
    api
      .httpsPreflight(id, real)
      .then((r) => live && setPf(r))
      .catch(() => live && setPf(null));
    return () => {
      live = false;
    };
  }, [id, eff, realKey]);

  const toggle = (d: string) => setPicked((p) => (p.includes(d) ? p.filter((x) => x !== d) : [...p, d]));

  const ok =
    picked.length > 0 &&
    (eff === "selfsigned" ||
      (eff === "letsencrypt" && /^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email.trim()) && agree && real.length === picked.length) ||
      (eff === "existing" && !!(existing || matches[0]?.name)) ||
      (eff === "custom" && cert.includes("BEGIN CERTIFICATE") && key.includes("PRIVATE KEY")));

  const submit = () =>
    onStart({
      server: site.server,
      name: site.name,
      file: site.file,
      domains: picked,
      method: eff,
      email: eff === "letsencrypt" ? email.trim() : null,
      agree,
      redirect: !site.ssl && redirect,
      cert: eff === "custom" ? cert : null,
      key: eff === "custom" ? key : null,
      chain: eff === "custom" && chain.trim() ? chain : null,
      existing: eff === "existing" ? existing || matches[0]?.name : null,
    });

  const dnsRow = (d: string) => {
    const hit = pf?.dns.find((x) => x.domain === d);
    if (!pf || !hit) return null;
    if (hit.ips.length === 0) return <span className="pill bad">no DNS record</span>;
    const mine = hit.ips.some((ip) => pf.local.includes(ip));
    return <span className={`pill ${mine ? "ok" : "warn"}`}>{mine ? "points here" : `points to ${hit.ips[0]}`}</span>;
  };

  return (
    <Modal
      title={`Add HTTPS · ${site.domains[0] || site.name}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={submit}>
            {eff === "letsencrypt" ? "Get certificate" : eff === "selfsigned" ? "Create & enable" : "Enable HTTPS"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <div className="field span2">
          <span>Domains</span>
          {domains.length === 0 && <em>This site has no usable domain name. Set a server_name first.</em>}
          {domains.map((d) => (
            <label key={d} className="check">
              <input type="checkbox" checked={picked.includes(d)} onChange={() => toggle(d)} />
              <code>{d}</code>
              {eff === "letsencrypt" && dnsRow(d)}
            </label>
          ))}
        </div>

        <div className="field span2">
          <span>Certificate</span>
          <div className="method-grid">
            {options.map(([k, t, d]) => (
              <button key={k} type="button" className={`kind ${eff === k ? "on" : ""}`} onClick={() => setMethod(k)}>
                <b>{t}</b>
                <small>{d}</small>
              </button>
            ))}
          </div>
        </div>

        {eff === "letsencrypt" && (
          <>
            <label className="field span2">
              <span>Email for expiry notices</span>
              <input type="email" placeholder="you@example.com" value={email} onChange={(e) => setEmail(e.target.value)} />
              <em>Used by Let’s Encrypt only to warn you if a renewal fails.</em>
            </label>
            <div className="field span2">
              <label className="check">
                <input type="checkbox" checked={agree} onChange={(e) => setAgree(e.target.checked)} />
                <span>I agree to the Let’s Encrypt Subscriber Agreement (letsencrypt.org/repository).</span>
              </label>
            </div>
            {pf && (
              <div className="field span2 pf-list">
                <span>Before we ask</span>
                <div className="row">
                  <i className={`dot ${pf.port80 ? "ok" : "bad"}`} /> {pf.port80 ? "Something is listening on port 80" : "Nothing is listening on port 80, which validation needs"}
                </div>
                {!pf.certbot && <div className="row muted">certbot is not installed yet; it will be installed first.</div>}
                {pf.dns.some((x) => x.ips.length && !x.ips.some((ip) => pf.local.includes(ip))) && (
                  <div className="row muted">A domain points at a different address than this server’s own. That is fine behind NAT or a proxy; otherwise validation will fail.</div>
                )}
                <div className="row muted">Port 80 must also be open in the firewall and reachable from the internet.</div>
              </div>
            )}
            {real.length !== picked.length && <div className="error-box span2">Wildcard names need DNS validation, which is not supported here. Untick them.</div>}
          </>
        )}

        {eff === "existing" && (
          <label className="field span2">
            <span>Certificate</span>
            <select value={existing || matches[0]?.name || ""} onChange={(e) => setExisting(e.target.value)}>
              {matches.map((c: Cert) => (
                <option key={c.name} value={c.name ?? ""}>
                  {c.name} · {c.domains.join(", ")} · {c.daysLeft} days left
                </option>
              ))}
            </select>
          </label>
        )}

        {eff === "custom" && (
          <>
            <label className="field span2">
              <span>Certificate (PEM)</span>
              <textarea className="mono" placeholder="-----BEGIN CERTIFICATE-----" value={cert} onChange={(e) => setCert(e.target.value)} />
            </label>
            <label className="field span2">
              <span>Private key (PEM)</span>
              <textarea className="mono" placeholder="-----BEGIN PRIVATE KEY-----" value={key} onChange={(e) => setKey(e.target.value)} />
              <em>Sent straight to the server over SSH and saved there with owner-only access. It is not stored in this app. Keys with a passphrase are not supported.</em>
            </label>
            <label className="field span2">
              <span>Intermediate chain (optional)</span>
              <textarea className="mono" placeholder="-----BEGIN CERTIFICATE-----" value={chain} onChange={(e) => setChain(e.target.value)} />
            </label>
          </>
        )}

        {eff === "selfsigned" && <div className="muted small span2">Creates a one-year certificate on the server. Visitors’ browsers will show a security warning.</div>}

        {!site.ssl && (
          <div className="field span2">
            <label className="check">
              <input type="checkbox" checked={redirect} onChange={(e) => setRedirect(e.target.checked)} />
              <span>Send HTTP visitors to HTTPS automatically</span>
            </label>
          </div>
        )}
      </div>
    </Modal>
  );
}
