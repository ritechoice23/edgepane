import { useId, type ReactNode } from "react";

const labels = {
  overview: "Overview", domains: "Domains", history: "Deployments", scripts: "Scripts",
  environment: "Environment", runtime: "Runtime", logs: "Logs", settings: "Settings",
};
export type Tab = keyof typeof labels;

export function SiteTabs({ tabs, current, select, dirty, children }: {
  tabs: Tab[];
  current: Tab;
  select: (tab: Tab) => void;
  dirty?: Partial<Record<Tab, boolean>>;
  children: ReactNode;
}) {
  const id = useId();
  return <>
    <div className="dp-tabs" role="tablist" aria-label="Site sections">
      {tabs.map((tab, i) => (
        <button key={tab} id={id + tab} role="tab" aria-selected={current === tab}
          aria-controls={id} tabIndex={current === tab ? 0 : -1}
          className={current === tab ? "on" : ""} onClick={() => select(tab)}
          onKeyDown={(event) => {
            const next = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[event.key];
            if (next === undefined) return;
            event.preventDefault();
            const target = tabs[(next + tabs.length) % tabs.length];
            select(target);
            document.getElementById(id + target)?.focus();
          }}>
          {labels[tab]}{dirty?.[tab] && <i className="dp-dirty" aria-label="Unsaved changes" title="Unsaved changes" />}
        </button>
      ))}
    </div>
    <div key={current} className="dp-scroll" id={id} role="tabpanel" tabIndex={0} aria-labelledby={id + current}>
      {children}
    </div>
  </>;
}
