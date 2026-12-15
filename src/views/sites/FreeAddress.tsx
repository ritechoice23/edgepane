import { useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import { previewName } from "../../lib/deploy.ts";
import { isIp } from "../../lib/ipAddress.ts";
import type { Address, Site } from "../../types/manage.ts";
import { Group, Notice, Row, SUDO_HINT, adminRequired } from "./parts.tsx";
import type { Ctx } from "./parts.tsx";

interface CardProps {
  ctx: Ctx;
  /** the site's name, the first part of its address */
  name: string;
  /** a web server (Nginx or Apache) is installed */
  canHost: boolean;
  /** make the address, open to one address or to anyone (null) */
  onCreate: (ip: string, allowIp: string | null) => void;
  /** install Nginx, then look again */
  onInstallWeb: () => void;
}

/** What a free address is, said plainly before it is made. */
export const FREE_NOTES = [
  "Preview only. It uses plain HTTP, so anything typed on the site, including passwords, travels unencrypted. Do not use real logins or private data.",
  "It is free and runs on a shared public service (sslip.io). If that service is down the link stops working, and other sites on the same name can set cookies your app will receive.",
  "For HTTPS, add your own domain.",
];

/** The question before a preview is opened to everyone. */
export const OPEN_TO_ALL = "Anyone who has the link will be able to open this site, over plain HTTP. Continue?";

/** A running site with no address yet: offer a free one, limited to the user by default. */
export function FreeAddressCard({ ctx, name, canHost, onCreate, onInstallWeb }: CardProps) {
  const [addr, setAddr] = useState<Address | null>(null);
  const [err, setErr] = useState("");
  const [ip, setIp] = useState("");
  const [who, setWho] = useState<"me" | "anyone">("me");
  const [me, setMe] = useState("");

  useEffect(() => {
    if (!canHost) return;
    let live = true;
    api
      .siteAddress(ctx.id, ctx.session.host)
      .then((a) => {
        if (!live) return;
        setAddr(a);
        setIp(a.ip ?? "");
        setMe(a.me ?? "");
      })
      .catch((e) => live && setErr(errText(e)));
    return () => {
      live = false;
    };
  }, [ctx.id, ctx.session.host, canHost]);

  const domain = previewName(name, ip);
  const ready = !!domain && (who === "anyone" || isIp(me));
  const blocked = adminRequired(ctx);

  if (!canHost) {
    return (
      <Notice
        tone=""
        action={
          <button className="btn sm primary" disabled={ctx.busy || blocked} title={blocked ? SUDO_HINT : undefined} onClick={onInstallWeb}>
            Install Nginx
          </button>
        }
      >
        <b>Your site is running but has no address.</b> A web server (Nginx) is needed to give it one. Install it, then get a free address.
      </Notice>
    );
  }

  return (
    <Group title="Address">
      <Row name="Your site is running but has no address" help="Get a free address now. Nothing is public until you press the button.">
        <span className="muted small">No domain needed</span>
      </Row>
      <Row name="Server address" help={err ? err : addr?.private ? "This is a private address: only computers on the same network can open the site." : addr && !addr.ip ? "Could not tell from here. Enter the server's public IPv4 address." : undefined}>
        <input className="dp-mid mono" value={ip} placeholder="203.0.113.7" spellCheck={false} onChange={(e) => setIp(e.target.value)} aria-label="Server IPv4 address" />
      </Row>
      <Row name="Who can open it" help={who === "me" ? "Everyone else sees an error page. You can open it up later." : "Anyone who has the link can open it."}>
        <span className="dp-actions">
          <select value={who} onChange={(e) => setWho(e.target.value as "me" | "anyone")} aria-label="Who can open it">
            <option value="me">Only me</option>
            <option value="anyone">Anyone with the link</option>
          </select>
          {who === "me" && <input className="dp-mid mono" value={me} placeholder="your IP address" spellCheck={false} onChange={(e) => setMe(e.target.value)} aria-label="Your IP address" aria-invalid={!!me.trim() && !isIp(me)} />}
        </span>
      </Row>
      <Row name={domain ?? "Enter the server's address"} help="The address the site will have.">
        <button className="btn primary" disabled={!ready || ctx.busy || blocked} title={blocked ? SUDO_HINT : undefined} onClick={() => {
          if (!domain || (who === "anyone" && !confirm(OPEN_TO_ALL))) return;
          onCreate(ip.trim(), who === "me" ? me.trim() : null);
        }}>
          Get free address
        </button>
      </Row>
      <div className="dp-note-line set-help">
        {FREE_NOTES.map((n) => (
          <p key={n} style={{ margin: "var(--sp-1) 0" }}>
            {n}
          </p>
        ))}
      </div>
    </Group>
  );
}

interface AccessProps {
  ctx: Ctx;
  site: Site;
  onChanged: () => void;
}

/** Who can open a site that has a free address, and the two ways to change it. */
export function AccessRow({ ctx, site, onChanged }: AccessProps) {
  const [busy, setBusy] = useState(false);
  const run = async (ip: string | null, done: string) => {
    setBusy(true);
    try {
      await api.siteAccess(ctx.id, site.file, site.domains[0], ip);
      ctx.toast(done);
      onChanged();
    } catch (e) {
      ctx.toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };
  const mine = async () => {
    setBusy(true);
    try {
      const a = await api.siteAddress(ctx.id, ctx.session.host);
      if (!a.me) {
        ctx.toast("EdgePane cannot tell which address you connect from, for example through a jump host. Edit the configuration to set one.", "error");
        setBusy(false);
        return;
      }
      await api.siteAccess(ctx.id, site.file, site.domains[0], a.me);
      ctx.toast(`Only ${a.me} can open it now`);
      onChanged();
    } catch (e) {
      ctx.toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };
  const limited = !!site.access;
  return (
    <Row name={limited ? `Only ${site.access} can open it` : "Anyone with the link can open it"} help={limited ? "Everyone else sees an error page. If your IP address changed, allow the current one." : "Preview addresses are public to anyone who has the link."}>
      <span className="dp-actions">
        <button className="btn sm" disabled={busy || ctx.busy} onClick={() => void mine()}>
          {limited ? "Allow my current IP" : "Only my IP"}
        </button>
        {limited && (
          <button className="btn sm" disabled={busy || ctx.busy} onClick={() => confirm(OPEN_TO_ALL) && void run(null, "Anyone with the link can open it now")}>
            Anyone with the link
          </button>
        )}
      </span>
    </Row>
  );
}
