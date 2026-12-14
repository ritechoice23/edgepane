import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import type { DeploySpec, Need } from "../../types/deploy.ts";
import { Group, Row } from "./parts.tsx";
import type { Ctx } from "./parts.tsx";

const PILL: Record<Need["state"], [string, string]> = {
  ok: ["ok", "Installed"],
  missing: ["bad", "Missing"],
  warn: ["warn", "Check"],
  optional: ["", "Optional"],
};

interface Props {
  ctx: Ctx;
  spec: DeploySpec;
  /** databases and caches the project was found to use */
  services: string[];
}

/** What the site needs on its server, whether each is there, and a button to install what is not. */
export default function Needs({ ctx, spec, services }: Props) {
  const [list, setList] = useState<Need[] | null>(null);
  const [err, setErr] = useState("");
  const [tick, setTick] = useState(0);
  const admin = ctx.elevated || ctx.session.isRoot;

  const key = JSON.stringify([spec.owner, spec.runtime, spec.version, spec.serve, services]);
  const req = useMemo(() => ({ owner: spec.owner, runtime: spec.runtime, version: spec.version, serve: spec.serve, services }), [key]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!/^[a-z_][a-z0-9_-]{0,31}$/.test(req.owner)) {
      setList(null);
      return;
    }
    let live = true;
    // wait for typing in the settings above to pause
    const wait = setTimeout(() => {
      api
        .siteNeeds(ctx.id, req)
        .then((l) => {
          if (!live) return;
          setList(l);
          setErr("");
        })
        .catch((e) => live && setErr(errText(e)));
    }, 350);
    return () => {
      live = false;
      clearTimeout(wait);
    };
  }, [ctx.id, req, tick]);

  const recheck = useCallback(() => setTick((n) => n + 1), []);

  // look again whenever the user comes back to this window, for example after installing by hand
  useEffect(() => {
    const on = () => document.visibilityState === "visible" && recheck();
    document.addEventListener("visibilitychange", on);
    return () => document.removeEventListener("visibilitychange", on);
  }, [recheck]);

  const install = (n: Need) => {
    ctx.job(n.fixLabel, (jid) => api.siteNeedInstall(ctx.id, jid, spec.owner, n.fix), () => recheck());
  };

  const todo = (list ?? []).filter((n) => n.state === "missing" || n.state === "warn").length;
  const needsAdmin = (n: Need) => n.fix !== "mise";

  return (
    <Group
      title="What this site needs on the server"
      note={
        list && !admin && (list ?? []).some((n) => n.fix && needsAdmin(n))
          ? "Installing programs needs administrator rights. Turn Sudo on in the top bar, then press Install."
          : undefined
      }
    >
      {err && (
        <Row name="Could not check the server" help={err}>
          <button className="btn sm" onClick={recheck}>
            Try again
          </button>
        </Row>
      )}
      {!list && !err && (
        <Row name="Checking the server…" help="Looking at what is installed for this account. Nothing is changed.">
          <span className="muted small">Please wait</span>
        </Row>
      )}
      {(list ?? []).map((n) => {
        const [tone, word] = PILL[n.state];
        return (
          <Row key={n.id} name={n.label} help={n.detail || undefined}>
            <span className="dp-actions">
              <span className={`pill ${tone}`}>{word}</span>
              {n.fix && (
                <button className={`btn sm ${n.state === "missing" ? "primary" : ""}`} disabled={ctx.busy || (needsAdmin(n) && !admin)} title={needsAdmin(n) && !admin ? "Turn Sudo on in the top bar first" : undefined} onClick={() => install(n)}>
                  {n.fixLabel}
                </button>
              )}
            </span>
          </Row>
        );
      })}
      {list && (
        <Row name={todo ? `${todo} thing${todo === 1 ? "" : "s"} to sort out before deploying` : "Everything this site needs is there"} help="Checked as the account the site runs as, so tools installed only for it count.">
          <button className="btn sm" disabled={ctx.busy} onClick={recheck}>
            Check again
          </button>
        </Row>
      )}
    </Group>
  );
}
