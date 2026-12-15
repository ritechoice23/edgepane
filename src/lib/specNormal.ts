// The deploy settings the way the server keeps them. The server cleans a spec when it saves it (check_spec in
// sitedeploy.rs): scripts lose trailing whitespace, the version, address and folders are trimmed, and a process
// manager that does not apply is cleared. Comparing the raw draft with the saved copy would call a script that
// ends in a newline a conflict, so the screen compares and saves this form.
import type { DeploySpec } from "../types/deploy.ts";

const trimSlashes = (s: string) => s.trim().replace(/^\/+|\/+$/g, "");
const script = (s: string) => s.replace(/\r\n?/g, "\n").trimEnd();

/** A copy of the spec as the server would store it. Key order is kept, so two copies compare by JSON. */
export function normalizeSpec(spec: DeploySpec): DeploySpec {
  const runtime = spec.runtime.trim();
  const serve = spec.serve;
  let { supervisor, unit, pm2Name } = spec;
  if (serve !== "process") {
    supervisor = "none";
    unit = "";
    pm2Name = "";
  }
  if (supervisor === "systemd") pm2Name = "";
  else if (supervisor === "pm2") {
    unit = "";
    if (!pm2Name) pm2Name = spec.id;
  } else {
    unit = "";
    pm2Name = "";
  }
  const steps = { ...spec.steps };
  for (const key of Object.keys(steps) as (keyof typeof steps)[]) steps[key] = script(steps[key]);
  return {
    ...spec,
    repo: spec.repo.trim(),
    branch: spec.branch.trim(),
    runtime,
    version: runtime ? spec.version.trim() : "",
    appDir: trimSlashes(spec.appDir),
    publishDir: trimSlashes(spec.publishDir),
    healthUrl: spec.healthUrl.trim(),
    supervisor,
    unit,
    pm2Name,
    steps,
  };
}

/** Whether two specs are the same once the server would have cleaned both. A missing spec only equals a missing spec. */
export function sameNormalized(a: DeploySpec | null, b: DeploySpec | null): boolean {
  if (!a || !b) return a === b;
  return JSON.stringify(normalizeSpec(a)) === JSON.stringify(normalizeSpec(b));
}

export interface SpecStatus {
  /** the draft has edits that saving would change on the server */
  dirty: boolean;
  /** somebody else changed the settings on the server while this draft was being edited */
  conflict: boolean;
}

/**
 * `draft` is what is on screen, `baseline` what the draft started from and `saved` what the server has now.
 * A save that the server cleaned (a trailing newline removed) leaves `saved` equal to the draft once cleaned:
 * that is not a conflict, and the caller adopts the server copy.
 */
export function specStatus(draft: DeploySpec, baseline: DeploySpec | null, saved: DeploySpec | null): SpecStatus {
  const dirty = !sameNormalized(draft, baseline);
  return { dirty, conflict: dirty && !!saved && !sameNormalized(saved, baseline) && !sameNormalized(draft, saved) };
}
