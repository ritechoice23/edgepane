import { api } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { STAGES } from "../../lib/deploy.ts";
import { normalizeSpec } from "../../lib/specNormal.ts";
import type { DeploySpec } from "../../types/deploy.ts";

/** The scripts a deploy of this spec would run, in order, as the server will read them. */
export function trustedScripts(spec: DeploySpec) {
  const clean = normalizeSpec(spec);
  return STAGES
    .filter((stage) => stage.key !== "onFailure" && !(spec.serve === "static" && stage.key === "start"))
    .filter((stage) => clean.steps[stage.key].trim() !== "" && !clean.disabledStages?.includes(stage.file))
    .map((stage) => ({ key: stage.key, label: stage.label, script: clean.steps[stage.key] }));
}

/**
 * Tell the server this repository's scripts may run. The first manual deploy is refused with NOT_TRUSTED until then.
 * TODO(S2): `api.deployTrust` is added with the backend change (deploy_trust). Until it exists the server has no such
 * check either, so there is nothing to record and this does nothing.
 */
export async function recordTrust(serverId: string, spec: Pick<DeploySpec, "id" | "owner">): Promise<void> {
  const call = (api as unknown as { deployTrust?: (id: string, site: string, owner: string) => Promise<unknown> }).deployTrust;
  if (call) await call(serverId, spec.id, spec.owner);
}

interface Props {
  spec: DeploySpec;
  /** the deploy that is about to run for the first time */
  action: string;
  onConfirm: () => void;
  onCancel: () => void;
}

/** Before the first deploy: the commands from the repository that will run, and as whom. */
export default function TrustDialog({ spec, action, onConfirm, onCancel }: Props) {
  const scripts = trustedScripts(spec);
  return (
    <Modal title="Run commands from this repository?" onClose={onCancel} wide footer={<>
      <button className="btn" onClick={onCancel}>Cancel</button>
      <button className="btn primary" autoFocus onClick={onConfirm}>{action}</button>
    </>}>
      <p className="dp-lead">
        These commands from the repository will run as <b className="mono">{spec.owner}</b>
        {spec.repo ? <> on the server, taken from <span className="mono">{spec.repo}</span>{spec.branch ? <> ({spec.branch})</> : null}</> : <> on the server</>}.
        Only continue if you trust its code.
      </p>
      {scripts.length === 0
        ? <p className="muted">No scripts are set, so a deploy only fetches the code.</p>
        : scripts.map((s) => (
          <section key={s.key} className="dp-stage">
            <div className="dp-stage-head"><b className="set-name">{s.label}</b></div>
            <pre className="log dp-trust-script" tabIndex={0} aria-label={`${s.label} script`}>{s.script}</pre>
          </section>
        ))}
    </Modal>
  );
}
