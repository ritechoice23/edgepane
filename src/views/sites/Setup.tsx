import { useEffect, useState } from "react";
import { errText } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { inspectTarget } from "./inspect.ts";
import type { Found, Target } from "./inspect.ts";
import Project from "./Project.tsx";
import type { Tab } from "./Project.tsx";
import type { Ctx } from "./parts.tsx";
import type { Web } from "./Web.tsx";

interface Props {
  ctx: Ctx;
  target: Target;
  taken: string[];
  tab: Tab;
  setTab: (t: Tab) => void;
  web: Web;
  onDirty: (dirty: boolean) => void;
  onCreated: (id: string, owner: string, deploy: boolean, account: string) => void;
  onReload: () => void;
  onClone: (dir: string) => void;
}

/** Looks at a folder, then offers the settings it found. Nothing on the server changes while this is open. */
export default function Setup({ ctx, target, taken, tab, setTab, web, onCreated, onReload, onClone, onDirty }: Props) {
  const [found, setFound] = useState<Found | null>(null);
  const [err, setErr] = useState("");
  const [again, setAgain] = useState(0);
  useEffect(() => {
    let live = true;
    setFound(null);
    setErr("");
    inspectTarget(ctx.id, target, ctx.session.user, taken)
      .then((f) => live && setFound(f))
      .catch((e) => live && setErr(errText(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx.id, target.root, target.port, again]);

  if (err)
    return (
      <div className="empty-state">
        <UiIcon name="git" size={28} />
        <h3>Could not look at the folder</h3>
        <p>{err}</p>
        <button className="btn" onClick={() => setAgain(again + 1)}>
          Try again
        </button>
      </div>
    );
  if (!found) return <p className="hint dp-pad">Looking at the project…</p>;
  if (found.kind === "stop")
    return (
      <div className="empty-state">
        <UiIcon name="git" size={28} />
        <h3>{found.title}</h3>
        <p>{found.text}</p>
        <span className="dp-actions">
          {found.clone && (
            <button className="btn primary" onClick={() => onClone(found.dir)}>
              Get the code…
            </button>
          )}
          <button className="btn" onClick={() => setAgain(again + 1)}>
            Look again
          </button>
        </span>
      </div>
    );
  return (
    <Project
      ctx={ctx}
      onDirty={onDirty}
      info={null}
      initial={found.initial}
      web={web}
      tab={tab === "overview" || tab === "history" ? "settings" : tab}
      setTab={setTab}
      onDeploy={() => {}}
      onRollback={() => {}}
      onCreated={onCreated}
      onReload={onReload}
    />
  );
}
