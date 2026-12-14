import { ago, dateTime, duration } from "../../lib/format.ts";
import { SERVE_LABEL, SUPERVISOR_LABEL, intervalLabel, resultLabel, shortSha, summarize, triggerLabel } from "../../lib/deploy.ts";
import type { DeployInfo } from "../../types/deploy.ts";
import type { Site } from "../../types/manage.ts";
import { copyText } from "../../lib/clipboard.ts";
import { Group, Notice, Row, type Ctx } from "./parts.tsx";

interface Props {
  ctx: Ctx;
  info: DeployInfo;
  sites: Site[];
  onTab: (t: "history" | "settings") => void;
  onDeploy: () => void;
  onLog: () => void;
}

/** The state of one deploy: what is live, how it got there and what needs attention. */
export default function Overview({ ctx, info, sites, onTab, onDeploy, onLog }: Props) {
  const spec = info.spec!;
  const sum = summarize(info);
  const last = info.last;
  const web = sites.filter((s) => s.root === spec.dir || s.root === `${spec.dir}/${spec.publishDir}`);
  const domain = web.flatMap((s) => s.domains)[0];
  const url = domain ? `${web.some((s) => s.ssl) ? "https" : "http"}://${domain}` : "";
  const trigger = info.history[0]?.trigger ?? "";

  return (
    <div className="dp-form">
      {last?.result === "fail" && (
        <Notice tone="bad" action={<button className="btn sm" onClick={onLog}>Show the log</button>}>
          <b>The last deploy failed.</b> {last.message}. {info.history[0]?.prev ? "The site was left as it was." : ""}
        </Notice>
      )}
      {last?.result === "rolledback" && (
        <Notice tone="warn" action={<button className="btn sm" onClick={onLog}>Show the log</button>}>
          <b>The last deploy failed and was undone.</b> {last.message} The previous version is running.
        </Notice>
      )}
      {info.pinned && (
        <Notice tone="warn" action={<button className="btn sm" disabled={ctx.busy} onClick={onDeploy}>Deploy latest</button>}>
          <b>Automatic deploys are paused.</b> You rolled back to {shortSha(info.pinned)}, so new commits wait until you deploy the latest version.
        </Notice>
      )}
      {info.dirty > 0 && (
        <Notice tone="warn" action={<button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: spec.dir })}>Open a terminal here</button>}>
          <b>{info.dirty} file{info.dirty === 1 ? " has" : "s have"} been changed on the server.</b> Deploys stop until they are committed or restored. Nothing is overwritten.
        </Notice>
      )}
      {spec.autoDeploy && info.bad && info.bad === info.history.find((h) => h.result !== "ok")?.sha && !info.pinned && (
        <Notice tone="">
          Commit {shortSha(info.bad)} failed to deploy. Automatic deploys wait for a newer commit.
        </Notice>
      )}

      <Group title="Status">
        <Row name="State">
          <span className={`pill ${sum.tone}`}>{sum.label}</span>
        </Row>
        <Row name="Version live" help={info.subject || undefined}>
          <button className="dp-link mono" title="Copy the commit" onClick={() => void copyText(info.head).then((ok) => ok && ctx.toast("Commit copied"))}>
            {shortSha(info.head) || "unknown"}
          </button>
        </Row>
        <Row name="Branch">
          <span className="mono dp-ro">{info.branch || spec.branch || "?"}</span>
        </Row>
        <Row name="Last deploy" help={last ? `${resultLabel(last.result)} in ${duration(last.secs)} · ${triggerLabel(trigger).toLowerCase()}` : undefined}>
          {last ? (
            <span title={dateTime(last.at)}>
              {ago(last.at)}{" "}
              <button className="dp-link" onClick={() => onTab("history")}>
                History
              </button>
            </span>
          ) : (
            <span className="muted">Never</span>
          )}
        </Row>
        {spec.supervisor === "systemd" && (
          <Row name="Service" help={spec.unit || `edgepane-${spec.id}.service`}>
            <span className={`pill ${info.service === "active" ? "ok" : info.service === "failed" ? "bad" : "warn"}`}>{info.service || "unknown"}</span>
          </Row>
        )}
        <Row name="Automatic deploys" help={spec.autoDeploy && info.checked ? `Last looked ${ago(info.checked)}` : undefined}>
          {spec.autoDeploy ? <span>On, {intervalLabel(spec.intervalMin)}</span> : <button className="dp-link" onClick={() => onTab("settings")}>Off. Turn on…</button>}
        </Row>
      </Group>

      <Group title="Site">
        {url && (
          <Row name="Address">
            <span className="mono dp-ro">{url}</span>
          </Row>
        )}
        <Row name="Served as" help={spec.serve === "process" ? `${SUPERVISOR_LABEL[spec.supervisor]}${spec.port ? ` · port ${spec.port}` : ""}` : spec.publishDir ? `Folder ${spec.publishDir}` : undefined}>
          <span>{SERVE_LABEL[spec.serve]}{spec.framework ? ` · ${spec.framework}` : ""}</span>
        </Row>
        <Row name="Code" help={spec.repo || undefined}>
          <span className="dp-actions">
            <button className="btn sm" onClick={() => ctx.openApp("files", { startPath: spec.dir })}>
              Files
            </button>
            <button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: spec.dir })}>
              Terminal
            </button>
          </span>
        </Row>
      </Group>
    </div>
  );
}

