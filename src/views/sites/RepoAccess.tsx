import { useCallback, useEffect, useState } from "react";
import { pushToken } from "../../lib/gitPush.ts";
import { api, errText } from "../../api.ts";
import type { GitAccount } from "../../types/git.ts";
import { Row } from "./parts.tsx";
import type { Ctx } from "./parts.tsx";

/** A GitHub repository address, as used by the server to decide whether an account applies. */
export const isGithub = (repo: string) => /^(https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)[\w.-]+\/[\w.-]+/i.test(repo.trim());

const explain = (e: unknown) => (errText(e) === "VAULT_LOCKED" ? "The vault is locked. Unlock it from Connections in Settings, then try again." : errText(e));

interface Props {
  ctx: Ctx;
  repo: string;
  site: string;
  owner: string;
  /** a new deploy: the choice is kept until it is saved. Otherwise it is applied to the server with the Apply button. */
  setup: boolean;
  account: string;
  onAccount: (a: string) => void;
}

/** Who the server reads the repository as: its own access (a public repository, or keys already set up) or a connected GitHub account. */
export default function RepoAccess({ ctx, repo, site, owner, setup, account, onAccount }: Props) {
  const [accounts, setAccounts] = useState<GitAccount[] | null>(null);
  const [loadErr, setLoadErr] = useState("");
  const [busy, setBusy] = useState(false);
  // a choice for a saved site waits for Apply: nothing on the server changes by picking
  const [choice, setChoice] = useState<string | null>(null);
  // what an Apply did, until the list could be read again
  const [applied, setApplied] = useState<string | null>(null);

  /** Read the connected accounts. Returns whether it worked; the reason is shown, never swallowed. */
  const refresh = useCallback(async (live: () => boolean = () => true) => {
    try {
      const l = await api.gitAccounts();
      if (!live()) return false;
      setAccounts(l.filter((a) => !a.disconnected));
      setLoadErr("");
      setApplied(null);
      return true;
    } catch (e) {
      if (live()) setLoadErr(explain(e));
      return false;
    }
  }, []);

  useEffect(() => {
    let live = true;
    void refresh(() => live);
    return () => {
      live = false;
    };
  }, [refresh]);

  // what a saved site uses now
  const known = accounts?.find((a) => a.holders.some((h) => h.server === ctx.id && h.site === site))?.id ?? "";
  const current = setup ? "" : applied ?? known;
  const value = setup ? account : choice ?? current;
  if (!isGithub(repo)) return null;

  const apply = async () => {
    if (choice === null || choice === current) return;
    setBusy(true);
    try {
      if (choice) {
        await pushToken(ctx.id, choice, site, owner);
        ctx.toast("This site can now read the repository.");
      } else if (current) {
        await api.gitTokenDrop(ctx.id, current, site);
        ctx.toast("This site went back to the server's own access.");
      }
    } catch (e) {
      // the server did not change: keep the choice so it can be tried again
      ctx.toast(explain(e), "error");
      setBusy(false);
      return;
    }
    // the change is made. Reading the list again is a separate step that may fail without undoing it.
    setApplied(choice);
    setChoice(null);
    setBusy(false);
    if (!(await refresh())) ctx.toast("The change was made, but the list of accounts could not be read again.", "error");
  };

  const pending = !setup && choice !== null && choice !== current;
  const unreadable = !!loadErr && accounts === null;
  const help = pending ? "Nothing changes on the server until you press Apply now." : loadErr
    ? `Could not read the connected accounts: ${loadErr} This site may use an account that is not shown.`
    : accounts?.length ? "A private repository needs an account. The server keeps a read-only copy of its token." : "Public repositories need none. For a private one, connect GitHub.";
  return (
    <Row name="Repository access" help={help}>
      <div className="set-input">
        <select value={value} disabled={busy || ctx.busy || unreadable} aria-label="Repository access" onChange={(e) => (setup ? onAccount(e.target.value) : setChoice(e.target.value === current ? null : e.target.value))}>
          {unreadable && <option value="">Could not read the accounts</option>}
          {!unreadable && <option value="">The server's own access</option>}
          {(accounts ?? []).map((a) => (
            <option key={a.id} value={a.id}>
              GitHub account {a.login}
            </option>
          ))}
        </select>
        {pending && <>
          <button className="btn sm primary" type="button" disabled={busy || ctx.busy} onClick={() => void apply()}>Apply now</button>
          <button className="btn sm ghost" type="button" disabled={busy} onClick={() => setChoice(null)}>Cancel</button>
        </>}
        {loadErr && <button className="btn sm" type="button" disabled={busy} onClick={() => void refresh()}>Try again</button>}
        <button className="btn sm" type="button" onClick={ctx.openAccounts}>
          {accounts?.length ? "Accounts…" : "Connect GitHub…"}
        </button>
      </div>
    </Row>
  );
}
