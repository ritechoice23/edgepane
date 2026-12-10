import { useState } from "react";
import type { ActivityProps } from "./activity/shared.tsx";
import { Timeline } from "./activity/Timeline.tsx";
import { Changes } from "./activity/Changes.tsx";
import { Versions } from "./activity/Versions.tsx";

type Tab = "timeline" | "changes" | "versions";
const TABS: [Tab, string][] = [["timeline", "Activity"], ["changes", "Detected changes"], ["versions", "File versions"]];

export default function Activity({ session, active, elevated }: ActivityProps) {
  const [tab, setTab] = useState<Tab>("timeline");
  return (
    <div className="obs">
      <div className="tabs-bar" style={{ paddingBlock: 8 }}>
        <div className="seg">
          {TABS.map(([k, l]) => (
            <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
              {l}
            </button>
          ))}
        </div>
      </div>
      {/* Tabs stay mounted so switching back is instant and keeps their filters. */}
      <div className="obs" style={{ display: tab === "timeline" ? "flex" : "none" }}>
        <Timeline session={session} active={active && tab === "timeline"} elevated={elevated} />
      </div>
      <div className="obs" style={{ display: tab === "changes" ? "flex" : "none" }}>
        <Changes session={session} active={active && tab === "changes"} />
      </div>
      <div className="obs" style={{ display: tab === "versions" ? "flex" : "none" }}>
        <Versions session={session} active={active && tab === "versions"} elevated={elevated} />
      </div>
    </div>
  );
}
