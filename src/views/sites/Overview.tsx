import { useState } from "react";
import { api, errText } from "../../api.ts";
import { ago, dateTime, duration } from "../../lib/format.ts";
import { SERVE_LABEL, SUPERVISOR_LABEL, intervalLabel, liveDir, resultLabel, shortSha, summarize, triggerLabel, workDir } from "../../lib/deploy.ts";
import type { DeployInfo } from "../../types/deploy.ts";
import { copyText } from "../../lib/clipboard.ts";
import { Group, Notice, Row, SUDO_HINT, adminRequired, type Ctx } from "./parts.tsx";
import { SiteSummary, type Web } from "./Web.tsx";
import { FreeAddressCard } from "./FreeAddress.tsx";

interface Props {
  ctx: Ctx;
  info: DeployInfo;
  web: Web;
  onTab: (t: "history" | "settings" | "domains" | "runtime") => void;
  onReload: () => void;
  onDeploy: () => void;
  onLog: () => void;
}

/** The state of one deploy: what is live, how it got there and what needs attention. */
export default function Overview({ ctx, info, web, onTab, onDeploy, onLog, onReload }: Props) {
  const spec = info.spec!;
  const sum = summarize(info);
  const last = info.last;
  const [pausing, setPausing] = useState(false);
  const paused = (info.pauseUntil ?? 0) > Date.now() / 1000;
  const stale = spec.autoDeploy && info.auto && info.runnerCurrent && !paused && !info.pinned &&
    info.checked > 0 && Date.now() / 1000 - info.checked > (spec.intervalMin * 2 + 2) * 60;
  const pause = async (minutes: number) => {
    setPausing(true);
    try {
      await api.deployPause(ctx.id, spec.id, spec.owner, minutes);
      onReload();
    } catch (e) { ctx.toast(errText(e), "error"); }
    finally { setPausing(false); }
  };
  // a site that builds releases is served from its current link; a web server set up before that still reads the code folder
  const codeRoot = workDir(spec);
  const stillOnCode = !!spec.releases && !!web.site?.enabled && ["static", "php"].includes(web.site.kind) && !!web.site.root
    && (web.site.root === codeRoot || web.site.root.startsWith(codeRoot + "/"));
  const [pointing, setPointing] = useState(false);
  const pointAtCurrent = async () => {
    const s = web.site;
    if (!s) return;
    if (!confirm(`Point ${s.domains[0] || s.name} at ${liveDir(spec)}?\n\nThe web server configuration is checked first and put back if it is refused. Visitors keep getting the same files.`)) return;
    setPointing(true);
    try {
      await api.siteRetarget(ctx.id, s.file, s.domains[0], codeRoot, liveDir(spec));
      ctx.toast("The website now follows the current release");
      web.onChanged();
    } catch (e) { ctx.toast(errText(e), "error"); }
    finally { setPointing(false); }
  };
  const trigger = info.history[0]?.trigger ?? "";
  // a deploy runs as the site's account: it needs Sudo unless that is who is signed in
  const blocked = adminRequired(ctx, spec.owner);
  const copyCommit = async () => {
    const ok = await copyText(info.head);
    ctx.toast(ok ? "Commit copied" : "Could not copy the commit", ok ? undefined : "error");
  };

  return (
    <div className="dp-form">
      {stale && <Notice tone="warn" action={<button className="btn sm" onClick={onReload}>Refresh</button>}>
        No scheduler check recorded since {dateTime(info.checked)}. Check cron and the server clock.
      </Notice>}
      {info.interrupted && <Notice tone="warn">A deployment was interrupted. The runner checks the previous release when it runs again.</Notice>}
      {info.envPending && <Notice tone="warn">An environment change is pending. The runner restores the previous variables on its next run if the change was interrupted.</Notice>}
      {info.queued && <Notice tone="">A deploy is queued.</Notice>}
      {stillOnCode && <Notice tone="warn" action={<button className="btn sm" disabled={pointing || ctx.busy || adminRequired(ctx)} title={adminRequired(ctx) ? SUDO_HINT : undefined} onClick={() => void pointAtCurrent()}>Point it at the current release</button>}>
        This website still reads the code folder, so a deploy is not switched in one step. Point it at the current release to get that.
      </Notice>}
      {info.running && info.runnerCurrent && !info.queued && <Notice tone="" action={
        <button className="btn sm" disabled={ctx.busy || blocked || spec.owner === "root" || !!info.ownerWarning || info.trusted === false}
          title={blocked ? SUDO_HINT : undefined}
          onClick={() => ctx.job("Queue deploy", (job) => api.deployQueue(ctx.id, job, spec.id, spec.owner))}>
          Queue deploy
        </button>
      }>A deploy is running.</Notice>}
      {last?.message.startsWith("Warning:") && <Notice tone="warn" action={<button className="btn sm" onClick={onLog}>View log</button>}>{last.message}</Notice>}
      {last?.result === "fail" && (
        <Notice tone="bad" action={<button className="btn sm" onClick={onLog}>Show the log</button>}>
          <b>The last deploy failed.</b> {last.message}.  Check the running version before retrying.
        </Notice>
      )}
      {last?.result === "rolledback" && (
        <Notice tone="warn" action={<button className="btn sm" onClick={onLog}>Show the log</button>}>
          <b>The last deploy failed and was undone.</b> {last.message} Code rollback does not revert database migrations.
        </Notice>
      )}
      {info.pinned && (
        <Notice tone="warn" action={<button className="btn sm" disabled={ctx.busy || blocked} title={blocked ? SUDO_HINT : undefined} onClick={onDeploy}>Deploy latest</button>}>
          <b>Automatic deploys are paused.</b> You rolled back to {shortSha(info.pinned)}, so new commits wait until you deploy the latest version.
        </Notice>
      )}
      {info.dirty > 0 && (
        <Notice tone="warn" action={<button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: workDir(spec) })}>Open a terminal here</button>}>
          <b>{info.dirty} file{info.dirty === 1 ? " has" : "s have"} been changed on the server.</b> Deploys stop until they are committed or restored. Nothing is overwritten.
        </Notice>
      )}
      {spec.branch && info.branch && spec.branch !== info.branch && <Notice tone="warn" action={<button className="btn sm" onClick={() => onTab("settings")}>Settings</button>}>
        The checkout uses {info.branch}. Switch it to {spec.branch} or change the deployment branch.
      </Notice>}
      {spec.autoDeploy && info.bad && info.bad === info.history.find((h) => h.result !== "ok")?.sha && !info.pinned && (
        <Notice tone="">
          Commit {shortSha(info.bad)} failed to deploy. Automatic deploys wait for a newer commit.
        </Notice>
      )}

      {!web.site && last?.result === "ok" && (
        <FreeAddressCard
          ctx={ctx}
          name={spec.id}
          canHost={web.canHost}
          onCreate={web.onFreeAddress}
          onInstallWeb={() => ctx.job("Installing Nginx", (jid) => api.siteNeedInstall(ctx.id, jid, spec.owner, "nginx"), () => onReload())}
        />
      )}

      <div className="dp-overview">
        <SiteSummary ctx={ctx} web={web} select={onTab} />
        <Group title="Deployment">
          <Row name="State">
            <span className={`pill ${sum.tone}`}>{sum.label === "Live" ? "Deployed" : sum.label}</span>
          </Row>
          <Row name="Current commit" help={info.subject || undefined}>
            <button className="dp-link mono" title="Copy the commit" onClick={() => void copyCommit()}>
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
                  View deployments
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
          <Row name="Automatic deployments" help={spec.autoDeploy && info.checked ? "Last checked " + ago(info.checked) : undefined}>
            {!spec.autoDeploy ? <button className="dp-link" onClick={() => onTab("settings")}>Enable in Settings</button>
              : !info.auto ? <span className="pill warn">Schedule missing</span>
              : info.pinned ? <span className="pill warn">Paused after rollback</span>
              : !info.runnerCurrent ? <button className="dp-link" onClick={() => onTab("settings")}>Update runner</button>
              : !info.verified ? <span>Waiting for first successful deployment</span>
              : <span className="dp-actions">
                  {paused ? <span>Paused until {dateTime(info.pauseUntil!)}</span> : <span>{intervalLabel(spec.intervalMin)}</span>}
                  <select aria-label="Pause automatic deployments" disabled={ctx.busy || pausing} value="" onChange={e => void pause(Number(e.target.value))}>
                    <option disabled value="">{paused ? "Manage pause" : "Pause"}</option>
                    {paused && <option value="0">Resume</option>}
                    <option value="60">1 hour</option>
                    <option value="1440">24 hours</option>
                  </select>
                </span>}
          </Row>
        </Group>
      </div>
      <Group title="Project">
        <Row name="Served as" help={spec.serve === "process" ? `${SUPERVISOR_LABEL[spec.supervisor]}${spec.port ? ` · port ${spec.port}` : ""}` : spec.publishDir ? `Folder ${spec.publishDir}` : undefined}>
          <span>{SERVE_LABEL[spec.serve]}{spec.framework ? ` · ${spec.framework}` : ""}</span>
        </Row>
        {spec.releases && <Row name="Releases" help={info.releases?.length
          ? `${info.releases.length} kept, newest ${ago(info.releases[0].at)}. Live: ${shortSha(info.releases.find(r => r.live)?.sha ?? "")}`
          : "None yet. The first deploy builds one."}>
          <span className="dp-actions">
            <button className="btn sm" onClick={() => ctx.openApp("files", { startPath: liveDir(spec).replace(/\/current(\/.*)?$/, "") })}>Files</button>
            <button className="dp-link" onClick={() => onTab("settings")}>Settings</button>
          </span>
        </Row>}
        <Row name="Code" help={<>{spec.repo && <>{spec.repo}<br /></>}{workDir(spec)}</>}>
          <span className="dp-actions">
            <button className="btn sm" onClick={() => ctx.openApp("files", { startPath: workDir(spec) })}>
              Files
            </button>
            <button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: workDir(spec) })}>
              Terminal
            </button>
          </span>
        </Row>
      </Group>
    </div>
  );
}

