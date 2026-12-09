import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import AddHttps from "./AddHttps.tsx";
import { KIND_LABEL, certState, daysText, sitesUsing } from "../lib/certs.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Cert, CertScan, HttpsReq, Site } from "../types/manage.ts";

const STATE_PILL: Record<"valid" | "expiring" | "expired", string> = { valid: "ok", expiring: "warn", expired: "bad" };

export interface CertificatesProps extends Pick<AppViewProps, "session" | "elevated"> {}

export default function Certificates({ session, elevated }: CertificatesProps) {
  const toast = useToast();
  const id = session.id;
  const [scan, setScan] = useState<CertScan | null>(null);
  const [sites, setSites] = useState<Site[]>([]);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState<Cert | null>(null);
  const [securing, setSecuring] = useState<Site | null>(null);

  const load = useCallback(async () => {
    try {
      const [s, w] = await Promise.all([api.certsScan(id), api.sitesList(id).catch(() => ({ sites: [] }))]);
      setScan(s);
      setSites(w.sites);
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    load();
  }, [load]);

  const { job, running, start, dismiss } = useJob((ok) => {
    toast(ok ? "Finished" : "That did not finish. See the details below.", ok ? "info" : "error");
    load();
  });

  const certs = scan?.certs || [];
  const hasCertbot = scan?.tools.includes("certbot");
  const lets = certs.filter((c) => c.name);
  const attention = certs.filter((c) => certState(c) !== "valid");
  const plain = useMemo(() => sites.filter((s) => s.enabled && !s.ssl && s.domains.length > 0), [sites]);

  const renew = (c: Cert | null, dry: boolean) =>
    start(`${dry ? "Testing renewal of" : "Renewing"} ${c ? c.name : "all certificates"}`, (j) => api.certsRenew(id, j, c ? c.name : null, dry, false));

  return (
    <div className="page">
      <div className="store-head">
        <div>
          <h2>SSL Certificates</h2>
          <span className="muted small">{scan ? `${certs.length} found${attention.length ? ` · ${attention.length} need attention` : ""}` : "Looking for certificates…"}</span>
        </div>
        <div className="head-actions">
          <button className="btn" disabled={running} onClick={load}>
            Rescan
          </button>
          {lets.length > 0 && (
            <button className="btn primary" disabled={running} onClick={() => renew(null, false)} title="Renews every Let's Encrypt certificate that is due">
              Renew all due
            </button>
          )}
        </div>
      </div>

      {error && <div className="error-box">{error}</div>}
      {!elevated && scan && certs.length === 0 && (
        <div className="cert-banner warn">Certificate folders are usually root-only. Turn Sudo on in the top bar, then rescan, to see everything.</div>
      )}

      {scan && hasCertbot && scan.renewal === "none" && lets.length > 0 && (
        <div className="cert-banner warn">
          <span className="grow">Nothing is set up to renew Let’s Encrypt certificates automatically, so they will expire.</span>
          <button className="btn sm primary" disabled={running} onClick={() => start("Turning on automatic renewal", (j) => api.certsAutorenew(id, j))}>
            Turn on auto-renewal
          </button>
        </div>
      )}
      {scan && lets.length > 0 && scan.renewal !== "none" && (
        <div className="cert-banner">
          <i className="dot ok" /> Automatic renewal is on ({scan.renewal === "timer" ? "systemd timer" : "cron"}).
        </div>
      )}

      {plain.length > 0 && (
        <div className="cert-banner">
          <span className="grow">
            {plain.length} website{plain.length > 1 ? "s" : ""} without HTTPS: {plain.map((s) => s.domains[0]).join(", ")}
          </span>
          <button className="btn sm" onClick={() => setSecuring(plain[0])}>
            Secure…
          </button>
        </div>
      )}

      {scan && certs.length === 0 && (
        <div className="empty-state">
          <UiIcon name="lock" size={44} stroke={1.3} />
          <h3>No certificates found</h3>
          <p className="muted">Add HTTPS to a website. A free Let’s Encrypt certificate takes about a minute.</p>
          {plain.length > 0 && (
            <button className="btn primary" onClick={() => setSecuring(plain[0])}>
              Add HTTPS to a website
            </button>
          )}
        </div>
      )}

      <div className="cert-list">
        {certs.map((c) => {
          const st = certState(c);
          const users = sitesUsing(c, sites);
          return (
            <div key={c.path} className={`cert-card ${st === "expired" ? "expired" : ""}`}>
              <div className="cert-top">
                <UiIcon name="lock" size={18} />
                <div className="grow">
                  <b>{c.domains[0] || c.subject}</b>
                  <span className="muted small">{c.domains.length > 1 ? c.domains.slice(1).join(", ") : c.issuer}</span>
                </div>
                <span className={`pill ${STATE_PILL[st]}`}>{daysText(c)}</span>
              </div>
              <div className="cert-meta">
                <span className="pill">{KIND_LABEL[c.kind] || c.kind}</span>
                {c.auth && <span className="pill">renews via {c.auth}</span>}
                {users.map((s) => (
                  <span key={s.id} className="pill ok">
                    {s.name}
                  </span>
                ))}
                {users.length === 0 && <span className="pill">not used by a website</span>}
                <span className="pill">until {c.notAfter.replace(/\s+\d\d:\d\d:\d\d/, "")}</span>
              </div>
              <div className="cert-path" title={c.path}>
                {c.path}
              </div>
              {c.name && (
                <div className="cert-actions">
                  <button className="btn sm" disabled={running} onClick={() => renew(c, false)}>
                    Renew now
                  </button>
                  <button className="btn sm" disabled={running} onClick={() => renew(c, true)}>
                    Test renewal
                  </button>
                  <button className="btn sm danger" disabled={running || users.length > 0} title={users.length ? "A website still uses this certificate" : ""} onClick={() => setConfirm(c)}>
                    Delete
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <JobPanel job={job} onDismiss={dismiss} />

      {confirm && (
        <Modal
          title={`Delete ${confirm.name}?`}
          onClose={() => setConfirm(null)}
          footer={
            <>
              <button className="btn" onClick={() => setConfirm(null)}>
                Cancel
              </button>
              <button
                className="btn danger"
                onClick={() => {
                  const name = confirm.name;
                  setConfirm(null);
                  if (!name) return; // only certbot-managed certificates (with a name) offer Delete
                  start(`Deleting ${name}`, (j) => api.certsDelete(id, j, name));
                }}
              >
                Delete certificate
              </button>
            </>
          }
        >
          <p>This removes the certificate and its key from the server and stops renewing it. It cannot be undone, but you can request a new one.</p>
        </Modal>
      )}

      {securing && (
        <AddHttps
          id={id}
          site={securing}
          certs={certs}
          onClose={() => setSecuring(null)}
          onStart={(req: HttpsReq) => {
            const name = securing.name;
            setSecuring(null);
            start(`Adding HTTPS to ${name}`, (j) => api.siteHttps(id, j, req));
          }}
        />
      )}
    </div>
  );
}
