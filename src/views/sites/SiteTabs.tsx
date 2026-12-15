import { useEffect, useId, useRef, type ReactNode } from "react";
import { arrowDelay, tabForKey } from "../../lib/tabNav.ts";

const labels = {
  overview: "Overview", domains: "Domains", history: "Deployments", scripts: "Scripts",
  environment: "Environment", runtime: "Runtime", logs: "Logs", settings: "Settings",
};
export type Tab = keyof typeof labels;

/** Tabs whose content is fetched, or is secret, when they open: moving past them with the arrow keys must not open them. */
const COSTLY: Tab[] = ["environment"];

export function SiteTabs({ tabs, current, select, dirty, children }: {
  tabs: Tab[];
  current: Tab;
  select: (tab: Tab) => void;
  dirty?: Partial<Record<Tab, boolean>>;
  children: ReactNode;
}) {
  const id = useId();
  const dwell = useRef<number | undefined>(undefined);
  const panel = useRef<HTMLDivElement>(null);
  const cancel = () => window.clearTimeout(dwell.current);
  useEffect(() => cancel, []);
  // the panel stays mounted across tabs (so what a tab holds survives), but each tab opens at the top
  useEffect(() => {
    cancel();
    if (panel.current) panel.current.scrollTop = 0;
  }, [current]);
  return <>
    <div className="dp-tabs" role="tablist" aria-label="Site sections">
      {tabs.map((tab, i) => (
        <button key={tab} id={id + tab} role="tab" aria-selected={current === tab}
          aria-controls={id} tabIndex={current === tab ? 0 : -1}
          className={current === tab ? "on" : ""} onClick={() => { cancel(); select(tab); }}
          onKeyDown={(event) => {
            const target = tabForKey(tabs, i, event.key);
            if (!target) return;
            event.preventDefault();
            document.getElementById(id + target)?.focus();
            cancel();
            const wait = arrowDelay(target, COSTLY);
            if (wait) dwell.current = window.setTimeout(() => select(target), wait);
            else select(target);
          }}>
          {labels[tab]}{dirty?.[tab] && <><i className="dp-dirty" aria-hidden="true" title="Unsaved changes" /><span className="sr-only"> (unsaved)</span></>}
        </button>
      ))}
    </div>
    <div ref={panel} className="dp-scroll" id={id} role="tabpanel" tabIndex={0} aria-labelledby={id + current}>
      {children}
    </div>
  </>;
}
