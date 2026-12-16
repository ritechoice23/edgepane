import type { DeploySpec, Detected, ServeKind, Supervisor } from "../../types/deploy.ts";
import { INTERVALS, SERVE_LABEL, SUPERVISOR_LABEL, intervalLabel, releasesAllowed, releasesDir } from "../../lib/deploy.ts";
import { useId, useState, type ReactNode } from "react";
import { Group, Row, Switch } from "./parts.tsx";

const RUNTIMES = ["", "node", "python", "ruby", "go", "java", "dotnet", "elixir"];
const RUNTIME_LABEL: Record<string, string> = { "": "Server default", node: "Node.js", python: "Python", ruby: "Ruby", go: "Go", java: "Java", dotnet: ".NET", elixir: "Elixir" };

interface Props {
  spec: DeploySpec;
  onChange: (s: DeploySpec) => void;
  /** a new deploy: the repository and the owner can still be chosen */
  setup: boolean;
}

interface GeneralProps extends Props {
  /** more rows for the Source group (who the server reads the repository as) */
  access?: ReactNode;
}

interface RuntimeProps extends Props {
  /** the program found running on the site's port, for context */
  detected?: Detected | null;
  /** a PM2 or systemd app that exists already: its name is fixed by what runs */
  adopted?: boolean;
  /** what the site needs on the server, with install buttons */
  needs?: ReactNode;
}

/** One path per line. The text is kept as typed (a new empty line must stay), and the list is what is on the lines. */
function SharedPaths({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const [text, setText] = useState(value.join("\n"));
  return <textarea className="dp-wide mono" rows={3} value={text} placeholder={"storage\npublic/uploads"} aria-label="Shared paths" spellCheck={false}
    onChange={(e) => { setText(e.target.value); onChange(e.target.value.split("\n").map((l) => l.trim()).filter(Boolean)); }} />;
}

/** The settings of one deploy as a grouped list, the way a settings pane in a desktop app looks. */
export default function General({ spec, onChange, setup, access }: GeneralProps) {
  const set = <K extends keyof DeploySpec>(k: K, v: DeploySpec[K]) => onChange({ ...spec, [k]: v });
  return (
    <div className="dp-form">
      <Group title="Source">
        <Row name="Repository" help={setup ? undefined : "Change the address with git remote set-url in the folder."}>
          {setup ? <input className="dp-wide mono" value={spec.repo} placeholder="https://github.com/you/project.git" onChange={(e) => set("repo", e.target.value)} spellCheck={false} /> : <span className="mono dp-ro">{spec.repo || "(none)"}</span>}
        </Row>
        <Row name="Branch" help="Empty uses the branch the folder is on.">
          <input className="dp-mid mono" value={spec.branch} placeholder="main" onChange={(e) => set("branch", e.target.value)} spellCheck={false} />
        </Row>
        <Row name="Folder" help="The top of the repository on the server.">
          <span className="mono dp-ro">{spec.dir}</span>
        </Row>
        <Row name="Website folder in the repository" help="Where the website is inside the repository, like apps/web. Builds and the app run from there. Empty means the top.">
          <input className="dp-mid mono" value={spec.appDir} placeholder="empty: the top" onChange={(e) => set("appDir", e.target.value)} spellCheck={false} />
        </Row>
        {access}
      </Group>
      <Group title="Updates">
        <Row name="Keep deployment logs" help="Older output expires after the next run. Each log keeps up to 256 KB.">
          <select value={spec.logRetention ?? 30} aria-label="Keep deployment logs" onChange={e => set("logRetention", Number(e.target.value))}>
            {[10, 30, 50, 100].map(n => <option key={n} value={n}>Last {n} runs</option>)}
          </select>
        </Row>
        <Row name="Go back when a deploy fails" help="The last working version is put back and started again.">
          <Switch on={spec.autoRollback} onChange={(v) => set("autoRollback", v)} label="Go back when a deploy fails" />
        </Row>
        <Row name="Deploy new commits automatically" help="After the first successful deployment, the server runs scripts from new commits even when EdgePane is closed. Enable only for a trusted branch.">
          <div className="set-input">
            {spec.autoDeploy && (
              <select value={spec.intervalMin} onChange={(e) => set("intervalMin", Number(e.target.value))} aria-label="How often">
                {[...new Set([...INTERVALS, spec.intervalMin])].sort((a, b) => a - b).map((m) => (
                  <option key={m} value={m}>
                    {intervalLabel(m)}
                  </option>
                ))}
              </select>
            )}
            <Switch on={spec.autoDeploy} onChange={(v) => set("autoDeploy", v)} label="Deploy new commits automatically" />
          </div>
        </Row>
      </Group>
    </div>
  );
}

export function RuntimeSettings({ spec, onChange, setup, detected, adopted, needs }: RuntimeProps) {
  const set = <K extends keyof DeploySpec>(k: K, v: DeploySpec[K]) => onChange({ ...spec, [k]: v });
  const versions = useId();
  const proc = spec.serve === "process";
  const files = spec.serve === "static" || spec.serve === "php-fpm";
  const port = (v: string) => set("port", v.trim() === "" ? null : Number(v.replace(/\D/g, "")) || null);

  return (
    <>

      <Group title="Application runtime" note={detected && detected.notes.length > 0 ? detected.notes.join(" ") : undefined}>
        <Row name="Execution account" help="Used for builds and deployments. Existing services keep their configured account.">
          {setup ? <input className="dp-mid mono" value={spec.owner} onChange={(e) => set("owner", e.target.value)} spellCheck={false} /> : <span className="mono dp-ro">{spec.owner}</span>}
        </Row>
        <Row name="Framework">
          <input className="dp-mid" value={spec.framework} placeholder="What it is" onChange={(e) => set("framework", e.target.value)} />
        </Row>
        <Row name="Language" help="Choose a version for this account or use the server default.">
          <div className="set-input">
            <select value={spec.runtime} aria-label="Language" onChange={(e) => onChange({ ...spec, runtime: e.target.value, version: "" })}>
              {RUNTIMES.map((r) => (
                <option key={r} value={r}>
                  {RUNTIME_LABEL[r]}
                </option>
              ))}
            </select>
            {spec.runtime && <><datalist id={versions}>
              {detected?.runtime === spec.runtime && detected.version && <option value={detected.version}>Detected in project</option>}
              {spec.runtime === "node" && <option value="lts">Long-term support</option>}
              <option value="latest">Latest release</option>
            </datalist><input list={versions} className="dp-ver mono" value={spec.version} placeholder={spec.runtime === "node" ? "lts" : "latest"} onChange={(e) => set("version", e.target.value)} spellCheck={false} aria-label="Runtime version" /></>}
          </div>
        </Row>
      </Group>

      <Group title="Serving & health">
        <Row name="How it is served">
          <select
            value={spec.serve}
            onChange={(e) => {
              const serve = e.target.value as ServeKind;
              onChange({ ...spec, serve, supervisor: serve === "process" ? (spec.supervisor === "none" && setup ? "systemd" : spec.supervisor) : "none", port: serve === "process" || serve === "container" ? spec.port : null });
            }}
          >
            {(Object.keys(SERVE_LABEL) as ServeKind[]).map((k) => (
              <option key={k} value={k}>
                {SERVE_LABEL[k]}
              </option>
            ))}
          </select>
        </Row>
        {proc && (
          <Row name="Process manager" help={spec.supervisor === "systemd" ? "A system service: restarts if it crashes and starts at boot." : spec.supervisor === "pm2" ? "PM2 is used because it already runs this app." : "EdgePane updates the code but does not restart the app."}>
            <select value={spec.supervisor} disabled={adopted && spec.supervisor === "systemd" && !!spec.unit} onChange={(e) => set("supervisor", e.target.value as Supervisor)}>
              {(Object.keys(SUPERVISOR_LABEL) as Supervisor[]).map((k) => (
                <option key={k} value={k}>
                  {SUPERVISOR_LABEL[k]}
                </option>
              ))}
            </select>
          </Row>
        )}
        {proc && spec.supervisor === "systemd" && spec.unit && (
          <Row name="Service" help="An existing service. EdgePane restarts it and does not rewrite it.">
            <span className="mono dp-ro">{spec.unit}</span>
          </Row>
        )}
        {proc && spec.supervisor === "pm2" && (
          <Row name="PM2 app name">
            <input className="dp-mid mono" value={spec.pm2Name} onChange={(e) => set("pm2Name", e.target.value)} spellCheck={false} />
          </Row>
        )}
        {(proc || spec.serve === "container") && (
          <Row name="Port" help="The port the app listens on. It is given to the app as PORT.">
            <input className="dp-ver mono" inputMode="numeric" value={spec.port ?? ""} onChange={(e) => port(e.target.value)} aria-label="Port" />
          </Row>
        )}
        {files && (
          <Row name="Folder to publish" help="Relative to the project. Empty serves the project folder itself.">
            <input className="dp-mid mono" value={spec.publishDir} placeholder="dist" onChange={(e) => set("publishDir", e.target.value)} spellCheck={false} />
          </Row>
        )}
        <Row name="Health check" help="An address that must answer after a deploy. Empty only checks that the service stays up.">
          <input className="dp-wide mono" value={spec.healthUrl} placeholder="http://127.0.0.1:3000/" onChange={(e) => set("healthUrl", e.target.value)} spellCheck={false} />
        </Row>
      </Group>

      <Group title="Releases" note={`Each deploy is built in its own folder under ${releasesDir(spec)} and made live by switching a link, so a failed build never touches what is running and going back is instant.`}>
        {(() => {
          const why = releasesAllowed(spec);
          return <Row name="Build each deploy in its own folder" help={why ?? "Turning it on changes nothing until the next deploy."}>
            <Switch on={!!spec.releases} disabled={!!why && !spec.releases} onChange={(v) => onChange({ ...spec, releases: v, keepReleases: spec.keepReleases || 3, shared: spec.shared ?? [] })} label="Build each deploy in its own folder" />
          </Row>;
        })()}
        {spec.releases && <>
          <Row name="Releases to keep" help="Older ones are removed after a good deploy. The live one and the one it replaced are never removed.">
            <select value={spec.keepReleases || 3} aria-label="Releases to keep" onChange={(e) => set("keepReleases", Number(e.target.value))}>
              {[2, 3, 4, 5, 7, 10].map((n) => <option key={n} value={n}>{n}</option>)}
            </select>
          </Row>
          <Row name="Shared between releases" stack help="One path per line, inside the website folder (storage, public/uploads, .env). What the site has now is kept, and every release links to it.">
            <SharedPaths value={spec.shared ?? []} onChange={(v) => set("shared", v)} />
          </Row>
        </>}
      </Group>

      {needs}
    </>
  );
}
