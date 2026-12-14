import { UiIcon } from "../../components/Icons.tsx";
import { Group, Row, type Ctx } from "./parts.tsx";
import { KIND_LABEL, WebsiteGroup, siteName, type Web } from "./Web.tsx";

interface Props {
  ctx: Ctx;
  web: Web;
  /** start setting up deploys for this website */
  onSetUp: () => void;
}

/** A website that has no deploys: what it is, and an offer to deploy it from Git. */
export default function Plain({ ctx, web, onSetUp }: Props) {
  const s = web.site!;
  return (
    <div className="dp-detail">
      <header className="dp-head">
        <div className="dp-title">
          <h2>{siteName(s)}</h2>
          <span className={`pill ${s.enabled ? "ok" : ""}`}>{s.enabled ? "Live" : "Off"}</span>
        </div>
        <div className="muted small dp-sub">
          {s.name} · {KIND_LABEL[s.kind] ?? s.kind} · {s.root || s.file}
        </div>
      </header>

      <div className="dp-scroll">
        <div className="dp-form">
          <WebsiteGroup ctx={ctx} web={web} />

          <Group title="Deploys" note="Nothing on the server changes until you review what was found and confirm.">
            <Row name="Deploy from Git" help="Fetch the latest code, build it, restart it and check it works. Go back to an earlier version when something breaks, and deploy by itself when you push.">
              <button className="btn sm primary" disabled={ctx.busy} onClick={onSetUp}>
                <UiIcon name="git" size={13} /> Set up deploys…
              </button>
            </Row>
          </Group>

          {s.root && (
            <Group title="Files">
              <Row name="Folder" help={s.root}>
                <span className="dp-actions">
                  <button className="btn sm" onClick={() => ctx.openApp("files", { startPath: s.root ?? undefined })}>
                    Files
                  </button>
                  <button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: s.root ?? "/var/www" })}>
                    Terminal
                  </button>
                </span>
              </Row>
            </Group>
          )}
        </div>
      </div>
    </div>
  );
}
