import { api } from "../api.ts";
import type { GitAccount } from "../types/git.ts";

/** Said before a broad token is given to a server that runs a repository's own build scripts. */
export const BROAD_WARNING =
  "This is a classic token that can change all of your repositories, not only read one. " +
  "The website's build scripts run on the server and can read it. " +
  "Use a fine-grained read-only token or a deploy key instead if you can.\n\nGive it to this server anyway?";

/** Whether the user must confirm before this account's token goes onto a server. */
export const needsBroadConfirm = (account: Pick<GitAccount, "broad"> | undefined): boolean => !!account?.broad;

/** Give a website the token of a connected account, asking first when the token is broader than reading code. */
export async function pushToken(serverId: string, accountId: string, site: string, owner: string, ask: (text: string) => boolean = (t) => window.confirm(t)): Promise<void> {
  const account = (await api.gitAccounts()).find((a) => a.id === accountId);
  if (needsBroadConfirm(account) && !ask(BROAD_WARNING)) throw new Error("Cancelled: the token was not given to the server.");
  await api.gitTokenPush(serverId, accountId, site, owner, needsBroadConfirm(account));
}
