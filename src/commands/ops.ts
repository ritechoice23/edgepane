import { invoke } from "@tauri-apps/api/core";
import type { BackupDb, BackupDiscovered, BackupItem, BackupJob, BackupView, CleanupItem, DockerContainer, DockerImage, DockerInspect, DockerStat, DockerStatus, DockerStorage, DockerSwarm, KubeStatus, KubeTable, KubeUsage, RestoreReq } from "../types/ops.ts";

export const opsCommands = {
  // backups
  backupJobs: (id: string) => invoke<BackupView[]>("backup_jobs", { id }),
  backupDiscover: (id: string) => invoke<BackupDiscovered>("backup_discover", { id }),
  backupSave: (id: string, job: BackupJob) => invoke<BackupJob>("backup_save", { id, job }),
  backupDelete: (id: string, job: string) => invoke<void>("backup_delete", { id, job }),
  backupRun: (id: string, job: string, run: string) => invoke<void>("backup_run", { id, job, run }),
  backupList: (id: string, job: string) => invoke<BackupItem[]>("backup_list", { id, job }),
  backupRemove: (id: string, job: string, stamp: string) => invoke<void>("backup_remove", { id, job, stamp }),
  backupRestore: (id: string, job: string, stamp: string, req: RestoreReq, run: string) => invoke<void>("backup_restore", { id, job, stamp, req, run }),
  backupDownload: (id: string, job: string, stamp: string, name: string, path: string) => invoke<void>("backup_download", { id, job, stamp, name, path }),
  // docker
  dockerStatus: (id: string) => invoke<DockerStatus>("docker_status", { id }),
  dockerContainers: (id: string) => invoke<DockerContainer[]>("docker_containers", { id }),
  dockerStats: (id: string) => invoke<DockerStat[]>("docker_stats", { id }),
  dockerAction: (id: string, name: string, action: string) => invoke<void>("docker_action", { id, name, action }),
  dockerLogs: (id: string, name: string, tail: number) => invoke<string>("docker_logs", { id, name, tail }),
  dockerExecCmd: (id: string, name: string) => invoke<string>("docker_exec_cmd", { id, name }),
  dockerInspect: (id: string, name: string) => invoke<DockerInspect>("docker_inspect", { id, name }),
  dockerImages: (id: string) => invoke<DockerImage[]>("docker_images", { id }),
  dockerPull: (id: string, image: string, run: string) => invoke<void>("docker_pull", { id, image, run }),
  dockerImageRemove: (id: string, image: string) => invoke<void>("docker_image_remove", { id, image }),
  dockerStorage: (id: string) => invoke<DockerStorage>("docker_storage", { id }),
  dockerCleanupPreview: (id: string, kind: string) => invoke<CleanupItem[]>("docker_cleanup_preview", { id, kind }),
  dockerCleanup: (id: string, kind: string, names: string[]) => invoke<number>("docker_cleanup", { id, kind, names }),
  dockerCompose: (id: string, project: string, action: string, run: string) => invoke<void>("docker_compose", { id, project, action, run }),
  dockerComposeFiles: (id: string, project: string) => invoke<{ dir: string; files: string[] }>("docker_compose_files", { id, project }),
  dockerBuild: (id: string, context: string, tag: string, dockerfile: string, run: string) => invoke<void>("docker_build", { id, context, tag, dockerfile, run }),
  dockerRegistries: (id: string) => invoke<string[]>("docker_registries", { id }),
  dockerLogin: (id: string, registry: string, username: string, password: string) => invoke<string>("docker_login", { id, registry, username, password }),
  dockerLogout: (id: string, registry: string) => invoke<void>("docker_logout", { id, registry }),
  dockerSwarm: (id: string) => invoke<DockerSwarm>("docker_swarm", { id }),
  dockerServiceAction: (id: string, name: string, action: string, replicas: number | null = null) => invoke<void>("docker_service_action", { id, name, action, replicas }),
  dockerServiceLogs: (id: string, name: string, tail: number) => invoke<string>("docker_service_logs", { id, name, tail }),
  // kubernetes
  kubeStatus: (id: string) => invoke<KubeStatus>("kube_status", { id }),
  kubeNamespaces: (id: string, ctx: string) => invoke<string[]>("kube_namespaces", { id, ctx }),
  kubeList: (id: string, ctx: string, ns: string, kind: string) => invoke<KubeTable>("kube_list", { id, ctx, ns, kind }),
  kubeTop: (id: string, ctx: string, ns: string, kind: string) => invoke<KubeUsage[]>("kube_top", { id, ctx, ns, kind }),
  kubeAction: (id: string, ctx: string, ns: string, kind: string, name: string, action: string, replicas: number | null = null) => invoke<string>("kube_action", { id, ctx, ns, kind, name, action, replicas }),
  kubeContainers: (id: string, ctx: string, ns: string, pod: string) => invoke<string[]>("kube_containers", { id, ctx, ns, pod }),
  kubeLogs: (id: string, ctx: string, ns: string, pod: string, container: string, tail: number, previous: boolean) => invoke<string>("kube_logs", { id, ctx, ns, pod, container, tail, previous }),
  kubeDescribe: (id: string, ctx: string, ns: string, kind: string, name: string) => invoke<string>("kube_describe", { id, ctx, ns, kind, name }),
  kubeExecCmd: (id: string, ctx: string, ns: string, pod: string, container: string) => invoke<string>("kube_exec_cmd", { id, ctx, ns, pod, container }),
  // fleet
  fleetTagsGet: () => invoke<Record<string, string[]>>("fleet_tags_get"),
  fleetTagsSet: (server: string, tags: string[]) => invoke<string[]>("fleet_tags_set", { server, tags }),
  fleetApply: (ids: string[], kind: "command" | "update", command: string, sudo: boolean, job: string) => invoke<number>("fleet_apply", { ids, kind, command, sudo, job }),
};

export type { BackupDb };
