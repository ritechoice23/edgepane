import { serviceLogQuery } from "../../lib/related.ts";
import type { Site } from "../../types/manage.ts";
import type { DeployInfo } from "../../types/deploy.ts";
import { Group, Row, type Ctx } from "./parts.tsx";
import { dateTime, duration } from "../../lib/format.ts";
import { resultLabel, shortSha } from "../../lib/deploy.ts";

export default function SiteLogs({ ctx, site, info, show }: {
  ctx: Ctx;
  site: Site | null;
  info?: DeployInfo;
  show?: (at?: number) => void;
}) {
  const spec = info?.spec;
  const service = site?.server === "nginx" ? "nginx.service" : site?.file.startsWith("/etc/httpd/") ? "httpd.service" : "apache2.service";
  return <div className="dp-form">
    {(site || spec?.supervisor === "systemd" || spec?.supervisor === "pm2") && <Group title="Live logs">
      {spec?.supervisor === "systemd" && <Row name="Application" help={spec.unit || 'edgepane-' + spec.id + '.service'}>
        <button className="btn sm" onClick={() => ctx.openApp("logs", { query: serviceLogQuery(spec.unit || 'edgepane-' + spec.id + '.service') })}>Open journal</button>
      </Row>}
      {spec?.supervisor === "pm2" && <Row name="Application" help={spec.pm2Name || spec.id}>
        <button className="btn sm" onClick={() => ctx.openApp("pm2")}>Open PM2</button>
      </Row>}
      {site?.logs?.map(log => <Row key={log.file} name={log.label} help={log.file}>
        <button className="btn sm" onClick={() => ctx.openApp("logs", { query: { file: log.file }, logSources: site.logs, configPath: site.file })}>Open log</button>
      </Row>)}
      {site && <Row name="Web server" help={service}>
        <button className="btn sm" onClick={() => ctx.openApp("logs", { query: serviceLogQuery(service), configPath: site.file })}>Open journal</button>
      </Row>}
    </Group>}
    {info && show && <Group title="Deployment output" note={info.runnerCurrent ? "Up to " + (spec?.logRetention ?? 30) + " logs, 256 KB each." : "Older runners may only keep the latest output."}>
      {!info.history.length && <Row name="No deployments yet"><span /></Row>}
      {info.history.slice(0, info.runnerCurrent ? (spec?.logRetention ?? 30) : 30).map((r,i) => <Row key={r.at + "-" + i} name={resultLabel(r.result) + " · " + shortSha(r.sha)} help={dateTime(r.at) + " · " + duration(r.secs)}>
        <button disabled={ctx.busy} className="btn sm" onClick={() => show(r.logId ?? (i ? r.at : undefined))}>View output</button>
      </Row>)}
    </Group>}
  </div>;
}
