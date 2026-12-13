import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import type { Service, ServiceAction } from "../types/core.ts";
import type { AppViewProps } from "../os/registry.tsx";
import { sameUnit, serviceLogQuery, unitBase } from "../lib/related.ts";

const level = (line: string) => (/\b(error|fail(ed|ure)?|fatal|panic|denied|critical)\b/i.test(line) ? "err" : /\bwarn(ing)?\b/i.test(line) ? "warn" : "");

interface LogViewProps {
  id: string;
  unit: string;
  onClose: () => void;
}

function LogView({ id, unit, onClose }: LogViewProps) {
  const [text, setText] = useState("Loading…");
  const box = useRef<HTMLDivElement>(null);

  const load = useCallback(async () => {
    try {
      setText((await api.serviceLogs(id, unit)) || "(no log entries)");
    } catch (e) {
      setText(errText(e));
    }
  }, [id, unit]);

  useEffect(() => {
    load();
  }, [load]);
  useEffect(() => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [text]);

  return (
    <Modal
      wide
      title={`Logs · ${unit}`}
      onClose={onClose}
      footer={
        <>
          <span className="muted small grow">Last 300 entries</span>
          <button className="btn" onClick={load}>
            Refresh
          </button>
        </>
      }
    >
      <div className="logview" ref={box}>
        {text.split("\n").map((l, i) => (
          <div key={i} className={`ll ${level(l)}`}>
            {l || " "}
          </div>
        ))}
      </div>
    </Modal>
  );
}

export default function Services({ session, active, unit: target, n, openApp }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [list, setList] = useState<Service[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [q, setQ] = useState("");
  const [exactUnit, setExactUnit] = useState(target);
  const [only, setOnly] = useState("all");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [logs, setLogs] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setList(await api.servicesList(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    } finally {
      setLoaded(true);
    }
  }, [id]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  // A search hit opens this window on one unit: show just it, wherever it was filtered out.
  useEffect(() => {
    if (!target) return;
    setExactUnit(target);
    setQ(unitBase(target));
    setOnly("all");
    setLogs(null);
  }, [target, n]);

  const act = async (unit: string, action: ServiceAction) => {
    setBusy(unit);
    try {
      await api.serviceAction(id, unit, action);
      toast(`${action[0].toUpperCase()}${action.slice(1)}: ${unit.replace(/\.service$/, "")}`);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };

  const counts = useMemo(
    () => ({
      running: list.filter((s) => s.active === "active").length,
      failed: list.filter((s) => s.active === "failed").length,
      total: list.length,
    }),
    [list]
  );

  const shown = useMemo(
    () =>
      list.filter(
        (s) =>
          (only === "all" || (only === "running" ? s.active === "active" : s.active === "failed")) &&
          (exactUnit ? sameUnit(s.unit, exactUnit) : (s.unit + s.description).toLowerCase().includes(q.toLowerCase()))
      ),
    [list, q, only, exactUnit]
  );

  return (
    <div className="page svc-page">
      <div className="chips">
        <div className="chip ok">
          <b>{counts.running}</b> running
        </div>
        <div className={`chip ${counts.failed ? "bad" : ""}`}>
          <b>{counts.failed}</b> failed
        </div>
        <div className="chip">
          <b>{counts.total}</b> total
        </div>
      </div>

      <div className="toolbar">
        <input className="search" placeholder="Search services…" value={q} onChange={(e) => { setExactUnit(undefined); setQ(e.target.value); }} />
        <div className="seg">
          {["all", "running", "failed"].map((o) => (
            <button key={o} className={only === o ? "on" : ""} onClick={() => setOnly(o)}>
              {o}
            </button>
          ))}
        </div>
        <span className="grow" />
        <button className="btn" onClick={load}>
          <UiIcon name="refresh" size={14} /> Refresh
        </button>
      </div>

      {error && <div className="error-box">{error}</div>}

      <div className="svc-list">
        {shown.map((s) => {
          const running = s.active === "active";
          const failed = s.active === "failed";
          const toggleable = s.enabled === "enabled" || s.enabled === "disabled";
          const isBusy = busy === s.unit;
          return (
            <div key={s.unit} className={`svc ${failed ? "failed" : ""}`}>
              <span className={`dot ${running ? "ok" : failed ? "bad" : ""}`} title={`${s.active} (${s.sub})`} />
              <div className="svc-main">
                <div className="svc-name">{s.unit.replace(/\.service$/, "")}</div>
                <div className="svc-desc">{s.description}</div>
              </div>
              <span className={`pill ${running ? "ok" : failed ? "bad" : ""}`}>{running ? s.sub : s.active}</span>
              {toggleable && (
                <label className="switch-row" title="Start at boot">
                  <span className="muted small">Boot</span>
                  <button
                    className={`switch ${s.enabled === "enabled" ? "on" : ""}`}
                    disabled={isBusy}
                    onClick={() => act(s.unit, s.enabled === "enabled" ? "disable" : "enable")}
                    aria-label="Start at boot"
                  >
                    <i />
                  </button>
                </label>
              )}
              <div className="svc-actions">
                {running ? (
                  <>
                    <button className="tbtn" disabled={isBusy} title="Restart" onClick={() => act(s.unit, "restart")}>
                      <UiIcon name="refresh" size={14} />
                    </button>
                    <button className="tbtn danger" disabled={isBusy} title="Stop" onClick={() => act(s.unit, "stop")}>
                      <UiIcon name="stop" size={12} />
                    </button>
                  </>
                ) : (
                  <button className="tbtn ok" disabled={isBusy} title="Start" onClick={() => act(s.unit, "start")}>
                    <UiIcon name="play" size={12} />
                  </button>
                )}
                <button className="tbtn" title="View logs" onClick={() => setLogs(s.unit)}>
                  <UiIcon name="list" size={14} />
                </button>
                <button className="tbtn" title="Open in the Logs window" onClick={() => openApp("logs", { query: serviceLogQuery(s.unit) })}>
                  <UiIcon name="logs" size={14} />
                </button>
              </div>
            </div>
          );
        })}
        {loaded && shown.length === 0 && !error && <div className="empty-state">No services match.</div>}
        {!loaded && <div className="empty-state">Reading systemd…</div>}
      </div>

      {logs && <LogView id={id} unit={logs} onClose={() => setLogs(null)} />}
    </div>
  );
}
