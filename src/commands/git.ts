import { invoke } from "@tauri-apps/api/core";
import type { Detected } from "../types/deploy.ts";
import type { Branches, DeviceStart, GitAccount, PollOut, RepoItem, SignInInfo, Tally } from "../types/git.ts";

export const gitCommands = {
  /** opens a github.com page in the browser */
  gitOpen: (url: string) => invoke<void>("git_open", { url }),
  gitSigninInfo: () => invoke<SignInInfo>("git_signin_info"),
  gitAccounts: () => invoke<GitAccount[]>("git_accounts"),
  gitDeviceStart: () => invoke<DeviceStart>("git_device_start"),
  gitDevicePoll: (deviceCode: string) => invoke<PollOut>("git_device_poll", { deviceCode }),
  gitTokenConnect: (token: string) => invoke<GitAccount>("git_token_connect", { token }),
  gitRepos: (account: string) => invoke<RepoItem[]>("git_repos", { account }),
  /** an empty account reads a public repository without signing in */
  gitBranches: (account: string, repo: string) => invoke<Branches>("git_branches", { account, repo }),
  /** `subdir`: where the site is inside the repository, when it is not at the top */
  gitDetect: (account: string, repo: string, branch: string, subdir?: string) => invoke<Detected>("git_detect", { account, repo, branch, subdir: subdir || null }),
  gitRepoFromUrl: (url: string) => invoke<string | null>("git_repo_from_url", { url }),
  /** a classic token (`broad`) is refused unless `allowBroad` is true, which the person must have confirmed */
  gitTokenPush: (id: string, account: string, site: string, owner: string, allowBroad = false) => invoke<void>("git_token_push", { id, account, site, owner, allowBroad }),
  gitTokenDrop: (id: string, account: string, site: string) => invoke<void>("git_token_drop", { id, account, site }),
  /** checks the token with GitHub first (renewing it when it can) and fails when it does not work */
  gitTokenRefresh: (account: string, allowBroad = false) => invoke<Tally>("git_token_refresh", { account, allowBroad }),
  gitDisconnect: (account: string) => invoke<Tally>("git_disconnect", { account }),
  gitSyncPending: () => invoke<Tally>("git_sync_pending"),
};
