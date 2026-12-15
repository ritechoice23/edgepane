import { invoke } from "@tauri-apps/api/core";
import type { DeployInfo, DeployInput, Inspect, Need, NeedsReq, Pair } from "../types/deploy.ts";

export const deployCommands = {
  deployStatus: (id: string) => invoke<DeployInfo[]>("deploy_status", { id }),
  siteInspect: (id: string, root: string, port: number | null, appDir?: string) => invoke<Inspect>("site_inspect", { id, root, port, appDir: appDir || null }),
  deployClone: (id: string, job: string, repo: string, branch: string, dir: string, owner: string, account: string | null, isolated: boolean) => invoke<void>("deploy_clone", { id, job, repo, branch, dir, owner, account, isolated }),
  deploySave: (id: string, job: string, input: DeployInput) => invoke<void>("deploy_save", { id, job, input }),
  deployPause: (id: string, site: string, owner: string, minutes: number) => invoke<void>("deploy_pause", { id, site, owner, minutes }),
  deployRun: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_run", { id, job, site, owner }),
  deployRollback: (id: string, job: string, site: string, owner: string, sha: string) => invoke<void>("deploy_rollback", { id, job, site, owner, sha }),
  deployRestart: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_restart", { id, job, site, owner }),
  deployStage: (id: string, job: string, site: string, owner: string, stage: string) => invoke<void>("deploy_stage", { id, job, site, owner, stage }),
  deployCommand: (id: string, job: string, site: string, owner: string, command: string) => invoke<void>("deploy_command", { id, job, site, owner, command }),
  deployLog: (id: string, site: string, owner: string, at?: number) => invoke<string>("deploy_log", { id, site, owner, at: at ?? null }),
  deployEnvGet: (id: string, site: string, owner: string) => invoke<Pair[]>("deploy_env_get", { id, site, owner }),
  deployEnvSet: (id: string, job: string, site: string, owner: string, port: number | null, env: Pair[], expected: Pair[]) => invoke<void>("deploy_env_set", { id, job, site, owner, port, env, expected }),
  siteNeeds: (id: string, req: NeedsReq) => invoke<Need[]>("site_needs", { id, req }),
  siteNeedInstall: (id: string, job: string, owner: string, action: string) => invoke<void>("site_need_install", { id, job, owner, action }),
  deployRemove: (id: string, job: string, site: string, removeAccount?: boolean) => invoke<void>("deploy_remove", { id, job, site, removeAccount: removeAccount ?? false }),
  /** confirms the repository may run code here; a first deploy fails with "NOT_TRUSTED" until this was called */
  deployTrust: (id: string, site: string, owner: string) => invoke<void>("deploy_trust", { id, site, owner }),
  /** stops a running deploy as a failed build (it goes back to the version that was running) */
  deployCancel: (id: string, site: string, owner: string) => invoke<string>("deploy_cancel", { id, site, owner }),
  /** deploys now, or when the running deploy ends: one more deploy waits at most (a second request is merged with it). Needs a current runner. */
  deployQueue: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_queue", { id, job, site, owner }),
  /** shows the output of the deploy that is running now */
  deployFollow: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_follow", { id, job, site, owner }),
};
