import { useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import type { GitAccount } from "../../types/git.ts";
import { Row } from "./parts.tsx";
import type { Ctx } from "./parts.tsx";

/** A GitHub repository address, as used by the server to decide whether an account applies. */
export const isGithub = (repo: string) => /^(https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)[\w.-]+\/[\w.-]+/i.test(repo.trim());

interface Props {
  ctx: Ctx;
  repo: string;
  site: string;
  owner: string;
  /** a new deploy: the choice is kept until it is saved. Otherwise it is applied to the server at once. */
  setup: boolean;
  account: string;
  onAccount: (a: string) => void;
}

/** Who the server reads the repository as: its own access (a public repository, or keys already set up) or a connected GitHub account. */
export default function RepoAccess({ ctx, repo, site, owner, setup, account, onAccount }: Props) {
  const [accounts, setAccounts] = useState<GitAccount[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    api.gitAccounts().then((l) => live && setAccounts(l.filter((a) => !a.disconnected))).catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  // what a saved site uses now
  const current = setup ? "" : accounts.find((a) => a.holders.some((h) => h.server === ctx.id && h.site === site))?.id ?? "";
  const value = setup ? account : current;
  if (!isGithub(repo)) return null;

  const change = async (next: string) => {
    if (setup) return onAccount(next);
    setBusy(true);
    try {
      if (next) {
        await api.gitTokenPush(ctx.id, next, site, owner);
        ctx.toast("This site can now read the repository.");
      } else if (current) {
        await api.gitTokenDrop(ctx.id, current, site);
        ctx.toast("This site went back to the server's own access.");
      }
      setAccounts((await api.gitAccounts()).filter((a) => !a.disconnected));
    } catch (e) {
      ctx.toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Row name="Repository access" help={accounts.length ? "A private repository needs an account. The server keeps a read-only copy of its token." : "Public repositories need none. For a private one, connect GitHub."}>
      <div className="set-input">
        <select value={value} disabled={busy || ctx.busy} aria-label="Repository access" onChange={(e) => void change(e.target.value)}>
          <option value="">The server's own access</option>
          {accounts.map((a) => (
            <option key={a.id} value={a.id}>
              GitHub account {a.login}
            </option>
          ))}
        </select>
        <button className="btn sm" type="button" onClick={ctx.openAccounts}>
          {accounts.length ? "Accounts…" : "Connect GitHub…"}
        </button>
      </div>
    </Row>
  );
}
