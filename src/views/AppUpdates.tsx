import type { ReactNode } from "react";
import { useAppUpdate } from "../appUpdate.tsx";
import { api } from "../api.ts";
import type { UpdateStatus } from "../updates.ts";

const Row = ({ name, help, children }: { name: string; help?: string; children?: ReactNode }) => (
  <div className="set-row">
    <div className="set-label">
      <div className="set-name">{name}</div>
      {help && <div className="set-help">{help}</div>}
    </div>
    <div className="set-control">{children}</div>
  </div>
);

function summary(s: UpdateStatus): string {
  switch (s.phase) {
    case "checking": return "Checking for updates…";
    case "current": return "EdgePane is up to date";
    case "available": return `Version ${s.info.version} is available`;
    case "downloading": return s.finished ? "Verifying update…" : s.percent === null ? "Downloading update…" : `Downloading update · ${s.percent}%`;
    case "ready": return `Version ${s.info.version} is ready to install`;
    case "installing": return "Installing update… EdgePane will restart";
    case "error": return s.message;
    default: return "Check whether a newer version is available";
  }
}

/** Settings → Updates: the installed version, a manual check, and whether new versions download by themselves. */
export default function AppUpdates() {
  const u = useAppUpdate();
  const { status } = u;
  const idle = status.phase === "idle" || status.phase === "current";
  const action =
    status.phase === "available" ? (
      u.manualOnly
        ? <button className="btn primary" onClick={() => void api.openReleasePage().catch(() => {})}>Download from GitHub</button>
        : <button className="btn primary" onClick={() => void u.download()}>Download update</button>
    )
    : status.phase === "ready" ? <button className="btn primary" onClick={() => void u.install()}>Restart to update</button>
    : status.phase === "error" ? <button className="btn" onClick={() => void u.retry()}>Try again</button>
    : status.phase === "downloading" ? <button className="btn" onClick={() => u.setDetailsOpen(true)}>View progress</button>
    : <button className="btn" disabled={!idle} onClick={() => void u.checkForUpdates(true)}>{status.phase === "checking" ? "Checking…" : "Check now"}</button>;

  return (
    <div className="obs-scroll">
      <div className="pref-sec">
        <h3>EdgePane updates</h3>
        <div className="pref-box">
          <Row name={summary(status)} help={u.version ? `Installed version ${u.version}` : undefined}>{action}</Row>
          {!u.manualOnly && (
            <Row name="Download updates in the background" help="New versions download quietly. EdgePane installs one when you quit, or when you choose Restart now. Your server connections are never closed without that.">
              <button className={`switch ${u.background ? "on" : ""}`} aria-pressed={u.background} aria-label="Download updates in the background" onClick={() => u.setBackground(!u.background)}>
                <i />
              </button>
            </Row>
          )}
        </div>
        <p className="set-help" style={{ marginTop: 10 }}>
          Every update is signed. EdgePane refuses any download that does not match the publisher’s key.
        </p>
      </div>
    </div>
  );
}
