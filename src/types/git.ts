// Shapes the Git account commands (src-tauri/src/gitprovider.rs) send and receive.

/** A server and site that holds a copy of an account's token. */
export interface Holder {
  server: string;
  site: string;
  owner: string;
}

/** A connected Git account. The token itself never reaches the page. */
export interface GitAccount {
  /** also the vault id, like git:github:octocat */
  id: string;
  login: string;
  name: string;
  /** app: signed in through the GitHub App; token: a token that was pasted */
  kind: "app" | "token";
  /** the token stops working by itself, so automatic deploys would stop with it */
  expiring: boolean;
  /** when it stops working, in seconds since 1970, if GitHub said */
  expiresAt: number | null;
  /** when the saved renewal token stops working, if there is one: after that the person must sign in again. Null for a sign-in that never expires. */
  refreshExpiresAt: number | null;
  /** a classic token: it can read and write everything the person owns */
  broad: boolean;
  addedAt: number;
  holders: Holder[];
  /** removed here; these servers still have a copy to clean up */
  disconnected: boolean;
}

export interface SignInInfo {
  available: boolean;
  installUrl: string;
}

export interface DeviceStart {
  deviceCode: string;
  userCode: string;
  verificationUri: string;
  interval: number;
  expiresIn: number;
}

export interface PollOut {
  status: "pending" | "slow" | "done" | "denied" | "expired" | "failed";
  interval: number;
  message: string;
  account: GitAccount | null;
}

export interface RepoItem {
  fullName: string;
  private: boolean;
  description: string;
  pushedAt: string;
  defaultBranch: string;
  cloneUrl: string;
}

export interface Branches {
  default: string;
  names: string[];
  private: boolean;
}

export interface Tally {
  done: number;
  /** servers that could not be reached now */
  offline: number;
  /** something still to do by hand, such as revoking the token at github.com */
  note?: string;
}
