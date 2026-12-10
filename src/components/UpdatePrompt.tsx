import { useId, useRef } from "react";
import { useAppUpdate } from "../appUpdate.tsx";
import { formatBytes, formatTimeRemaining, updateIndicatorLabel, type UpdateInfo, type UpdateStatus } from "../updates.ts";
import { api } from "../api.ts";

const TITLES: Partial<Record<UpdateStatus["phase"], string>> = {
  available: "Update available",
  downloading: "Downloading update",
  ready: "Update ready to install",
  installing: "Installing update",
  error: "Update failed",
};

const openReleasePage = () => void api.openReleasePage().catch(() => {});

function Versions({ info }: { info: UpdateInfo }) {
  return (
    <div className="update-versions">
      <span><span className="sr-only">Installed version </span>{info.currentVersion}</span>
      <span aria-hidden="true">→</span>
      <strong><span className="sr-only">New version </span>{info.version}</strong>
    </div>
  );
}

function Notes({ notes }: { notes: string[] }) {
  return (
    <details className="update-disclosure">
      <summary>What’s new</summary>
      <div className="update-notes">
        {notes.length > 0 && <ul>{notes.map((n, i) => <li key={i}>{n}</li>)}</ul>}
        <button type="button" className="update-link" onClick={openReleasePage}>Release notes on GitHub ↗</button>
      </div>
    </details>
  );
}

function Progress({ status }: { status: Extract<UpdateStatus, { phase: "downloading" }> }) {
  const done = formatBytes(status.downloaded) || "0 B";
  const size = status.total ? `${done} / ${formatBytes(status.total)}` : `${done} downloaded`;
  const speed = status.bytesPerSecond ? formatBytes(status.bytesPerSecond) : "";
  return (
    <div className="update-transfer">
      <progress className="update-meter" aria-label="Update download progress" max={100} value={status.percent ?? undefined} />
      <div className="update-stats">
        <span>{status.percent !== null && <strong>{status.percent}% </strong>}{status.downloaded || status.total ? size : "Connecting…"}</span>
        {speed && <span>{speed}/s</span>}
        {status.secondsRemaining !== null && <span>~{formatTimeRemaining(status.secondsRemaining)} left</span>}
      </div>
    </div>
  );
}

/** One non-modal card for every update state, with a small indicator that stays while an update is in play. */
export default function UpdatePrompt() {
  const update = useAppUpdate();
  const { status, detailsOpen, setDetailsOpen } = update;
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const verifying = status.phase === "downloading" && status.finished;
  const title = verifying ? "Verifying update" : TITLES[status.phase];
  const label = updateIndicatorLabel(status);
  const info = "info" in status ? status.info : null;
  const hide = () => {
    setDetailsOpen(false);
    trigger.current?.focus();
  };

  if (!label && !(title && detailsOpen)) return null;
  return (
    <div className="update-dock">
      <span className="sr-only" role="status">{title}</span>
      {title && detailsOpen && (
        <section
          id={id}
          className="update-card"
          data-phase={status.phase}
          aria-labelledby={`${id}-t`}
          onKeyDown={(e) => {
            if (e.key !== "Escape") return;
            e.stopPropagation();
            hide();
          }}
        >
          <header className="update-head">
            <div>
              <h2 id={`${id}-t`}>{title}</h2>
              {info && <Versions info={info} />}
            </div>
            <button type="button" className="icon-btn" aria-label="Hide update details" title={status.phase === "downloading" ? "Hide details and keep downloading" : "Hide update details"} onClick={hide}>×</button>
          </header>
          <div className="update-body">
            {status.phase === "available" && (
              <p>
                {update.manualOnly
                  ? "A new version of EdgePane is available. This install can’t update itself, so download the new package from GitHub."
                  : "A new version of EdgePane is ready to download. Your servers stay connected."}
              </p>
            )}
            {status.phase === "downloading" && <Progress status={status} />}
            {status.phase === "ready" && <p>EdgePane will install the update when you quit, or you can restart now. Open server connections will close.</p>}
            {status.phase === "installing" && <p>EdgePane will reopen after the update is installed.</p>}
            {(status.phase === "available" || status.phase === "ready") && <Notes notes={status.info.notes} />}
            {status.phase === "error" && (
              <>
                <p>{status.message}</p>
                {status.detail && (
                  <details className="update-disclosure">
                    <summary>Technical details</summary>
                    <p className="update-detail">{status.detail}</p>
                  </details>
                )}
              </>
            )}
          </div>
          {status.phase === "available" && (
            <footer className="update-actions">
              <button type="button" className="update-link" title="Hide this version until you check again or a newer one appears" onClick={update.skipVersion}>Skip this version</button>
              {update.manualOnly
                ? <button type="button" className="btn primary" onClick={openReleasePage}>Download from GitHub</button>
                : <button type="button" className="btn primary" onClick={() => void update.download()}>Download update</button>}
            </footer>
          )}
          {status.phase === "ready" && (
            <footer className="update-actions">
              <button type="button" className="update-link" onClick={hide}>Later</button>
              <button type="button" className="btn primary" onClick={() => void update.install()}>Restart now</button>
            </footer>
          )}
          {status.phase === "error" && (
            <footer className="update-actions">
              <button type="button" className="update-link" onClick={openReleasePage}>Download manually</button>
              <button type="button" className="btn" onClick={() => void update.retry()}>Try again</button>
            </footer>
          )}
        </section>
      )}
      {label && (
        <button type="button" ref={trigger} className="update-pill" data-phase={status.phase} title={title} aria-expanded={detailsOpen} aria-controls={detailsOpen ? id : undefined} onClick={() => setDetailsOpen(!detailsOpen)}>
          {status.phase === "downloading" && status.percent !== null && <span className="update-pill-bar" style={{ width: `${status.percent}%` }} aria-hidden="true" />}
          <span>{label}</span>
        </button>
      )}
    </div>
  );
}
