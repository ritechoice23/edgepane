import SiteLogs from "./SiteLogs.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { Group, Row, type Ctx } from "./parts.tsx";
import { DeleteWebsite, Domains, WebServer, KIND_LABEL, SiteSummary, siteName, type Web } from "./Web.tsx";

import { SiteTabs, type Tab } from "./SiteTabs.tsx";

interface Props {
  tab: Tab;
  setTab: (tab: Tab) => void;
  ctx: Ctx;
  web: Web;
  /** start setting up deploys for this website */
  onSetUp: () => void;
  matches?: string[];
  review?: (id: string) => void;
}

const TABS: Tab[] = ["overview", "domains", "runtime", "logs", "settings"];

/** A website that has no deploys: what it is, and an offer to deploy it from Git. */
export default function Plain({ ctx, web, tab, setTab, onSetUp, matches = [], review }: Props) {
  // the window keeps its tab when another website is chosen: a tab only a deploy has opens on Overview
  const current = TABS.includes(tab) ? tab : "overview";
  const s = web.site!;
  return (
    <div className="dp-detail">
      <header className="dp-head">
        <div className="dp-title">
          <h2>{siteName(s)}</h2>
          <span className={`pill ${s.enabled ? "ok" : ""}`}>{s.enabled ? "Enabled" : "Off"}</span>
        </div>
        <div className="muted small dp-sub">
          {s.name} · {KIND_LABEL[s.kind] ?? s.kind} · {s.root || s.file}
        </div>
      </header>

      <SiteTabs current={current} tabs={TABS} select={setTab}>
        {current === "logs" ? <SiteLogs ctx={ctx} site={s} /> : current === "settings" ? (
          <div className="dp-form">
            <Group title="Danger zone"><DeleteWebsite ctx={ctx} web={web} /></Group>
          </div>
        ) : current === "domains" ? <Domains ctx={ctx} web={web} /> : current === "runtime" ? <WebServer ctx={ctx} web={web} /> : (
        <div className="dp-form">
          <SiteSummary select={setTab} ctx={ctx} web={web} />

          {matches.length ? <Group title="Multiple deployments match this route" note="Review these projects separately before changing the web server.">
            {matches.map(id => <Row key={id} name={id}><button className="btn sm" onClick={() => review?.(id)}>Review project</button></Row>)}
          </Group> : s.deploymentId ? <Group title="Deployment unavailable" note="The web server still references this deployment. Restore it, review the configuration in Runtime, or set deploys up again to link them.">
            <Row name={s.deploymentId}>
              <span className="dp-actions">
                <button className="btn sm" onClick={() => setTab("runtime")}>Review routing</button>
                <button className="btn sm" disabled={ctx.busy} onClick={onSetUp}>Set up deploys…</button>
              </span>
            </Row>
          </Group> : <Group title="Deployments" note="Nothing on the server changes until you review what was found and confirm.">
            <Row name="Deploy from Git" help="Fetch the latest code, build it, restart it and check it works. Go back to an earlier version when something breaks, and deploy by itself when you push.">
              <button className="btn sm primary" disabled={ctx.busy} onClick={onSetUp}>
                <UiIcon name="git" size={13} /> Set up deploys…
              </button>
            </Row>
          </Group>}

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
      )}</SiteTabs>
    </div>
  );
}
