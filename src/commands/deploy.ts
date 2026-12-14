import { invoke } from "@tauri-apps/api/core";
import type { DeployInfo, DeployInput, Inspect, Need, NeedsReq, Pair } from "../types/deploy.ts";

export const deployCommands = {
  deployStatus: (id: string) => invoke<DeployInfo[]>("deploy_status", { id }),
  siteInspect: (id: string, root: string, port: number | null, appDir?: string) => invoke<Inspect>("site_inspect", { id, root, port, appDir: appDir || null }),
  deployClone: (id: string, job: string, repo: string, branch: string, dir: string, owner: string, account: string | null) => invoke<void>("deploy_clone", { id, job, repo, branch, dir, owner, account }),
  deploySave: (id: string, job: string, input: DeployInput) => invoke<void>("deploy_save", { id, job, input }),
  deployRun: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_run", { id, job, site, owner }),
  deployRollback: (id: string, job: string, site: string, owner: string, sha: string) => invoke<void>("deploy_rollback", { id, job, site, owner, sha }),
  deployRestart: (id: string, job: string, site: string, owner: string) => invoke<void>("deploy_restart", { id, job, site, owner }),
  deployStage: (id: string, job: string, site: string, owner: string, stage: string) => invoke<void>("deploy_stage", { id, job, site, owner, stage }),
  deployCommand: (id: string, job: string, site: string, owner: string, command: string) => invoke<void>("deploy_command", { id, job, site, owner, command }),
  deployLog: (id: string, site: string, owner: string) => invoke<string>("deploy_log", { id, site, owner }),
  deployEnvGet: (id: string, site: string, owner: string) => invoke<Pair[]>("deploy_env_get", { id, site, owner }),
  deployEnvSet: (id: string, job: string, site: string, owner: string, port: number | null, env: Pair[]) => invoke<void>("deploy_env_set", { id, job, site, owner, port, env }),
  siteNeeds: (id: string, req: NeedsReq) => invoke<Need[]>("site_needs", { id, req }),
  siteNeedInstall: (id: string, job: string, owner: string, action: string) => invoke<void>("site_need_install", { id, job, owner, action }),
  deployRemove: (id: string, job: string, site: string) => invoke<void>("deploy_remove", { id, job, site }),
};
