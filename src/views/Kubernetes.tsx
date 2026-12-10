import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { KubeRow, KubeStatus, KubeTable, KubeUsage } from "../types/ops.ts";

const TABS = [
  ["pods", "Pods"],
  ["deployments", "Deployments"],
  ["statefulsets", "StatefulSets"],
  ["daemonsets", "DaemonSets"],
  ["jobs", "Jobs"],
  ["cronjobs", "CronJobs"],
  ["services", "Services"],
  ["ingresses", "Ingresses"],
  ["nodes", "Nodes"],
  ["events", "Events"],
] as const;
type Kind = (typeof TABS)[number][0];

/** The singular name kubectl takes for each tab. */
const SINGULAR: Record<Kind, string> = { pods: "pod", deployments: "deployment", statefulsets: "statefulset", daemonsets: "daemonset", jobs: "job", cronjobs: "cronjob", services: "service", ingresses: "ingress", nodes: "node", events: "event" };
const NO_NS: Kind[] = ["nodes"];

function age(iso: string): string {
  const t = Date.parse(iso);
  if (!t) return "";
  const s = Math.max(0, Math.floor((Date.now() - t) / 1000));
  if (s < 90) return `${s}s`;
  if (s < 5400) return `${Math.round(s / 60)}m`;
  if (s < 129600) return `${Math.round(s / 3600)}h`;
  return `${Math.round(s / 86400)}d`;
}

type Confirm = { title: string; body: ReactNode; label: string; run: () => Promise<unknown> };

/** Pods, workloads, services and nodes of a cluster that `kubectl` on the server can reach. */
export default function Kubernetes({ session, active, openApp }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [status, setStatus] = useState<KubeStatus | null>(null);
  const [ctx, setCtx] = useState("");
  const [namespaces, setNamespaces] = useState<string[]>([]);
  const [ns, setNs] = useState("all");
  const [tab, setTab] = useState<Kind>("pods");
  const [table, setTable] = useState<KubeTable | null>(null);
  const [usage, setUsage] = useState<Record<string, KubeUsage>>({});
  const [filter, setFilter] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState("");
  const [logs, setLogs] = useState<KubeRow | null>(null);
  const [describe, setDescribe] = useState<KubeRow | null>(null);
  const [scaling, setScaling] = useState<{ row: KubeRow; n: string } | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const seq = useRef(0);

  const ready = !!status?.installed && !status.error;

  const loadStatus = useCallback(async () => {
    try {
      const s = await api.kubeStatus(id);
      setStatus(s);
    } catch (e) {
      setStatus({ installed: true, tool: "", version: "", sudo: false, error: errText(e), contexts: [], current: "" });
    }
  }, [id]);

  useEffect(() => {
    if (active) void loadStatus();
  }, [active, loadStatus]);

  useEffect(() => {
    if (!active || !ready) return;
    api.kubeNamespaces(id, ctx).then(setNamespaces).catch(() => setNamespaces([]));
  }, [active, ready, id, ctx]);

  const namespaced = !NO_NS.includes(tab);
  const nsArg = namespaced ? ns : "";

  const load = useCallback(async () => {
    const mine = ++seq.current;
    try {
      const t = await api.kubeList(id, ctx, nsArg, tab);
      if (mine === seq.current) {
        setTable(t);
        setErr("");
      }
    } catch (e) {
      if (mine === seq.current) setErr(errText(e));
    }
  }, [id, ctx, nsArg, tab]);

  // the list refreshes by itself while this window is in front
  useEffect(() => {
    if (!active || !ready) return;
    setTable(null);
    void load();
    const t = setInterval(load, 6000);
    return () => clearInterval(t);
  }, [active, ready, load]);

  // CPU and memory, when the cluster has the metrics server
  useEffect(() => {
    setUsage({});
    if (!active || !ready || (tab !== "pods" && tab !== "nodes")) return;
    let stop = false;
    const tick = () =>
      api
        .kubeTop(id, ctx, nsArg, tab)
        .then((l) => !stop && setUsage(Object.fromEntries(l.map((u) => [`${u.ns}/${u.name}`, u]))))
        .catch(() => !stop && setUsage({}));
    void tick();
    const t = setInterval(tick, 12000);
    return () => {
      stop = true;
      clearInterval(t);
    };
  }, [active, ready, id, ctx, nsArg, tab]);

  const act = async (r: KubeRow, action: string, done: string, replicas: number | null = null) => {
    setBusy(`${r.ns}/${r.name}`);
    try {
      await api.kubeAction(id, ctx, r.ns, SINGULAR[tab], r.name, action, replicas);
      toast(`${r.name}: ${done}`);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };

  const ask = (title: string, body: ReactNode, label: string, run: () => Promise<unknown>) => setConfirm({ title, body, label, run });

  const shell = async (r: KubeRow) => {
    try {
      const names = await api.kubeContainers(id, ctx, r.ns, r.name);
      openApp("terminal", { cmd: await api.kubeExecCmd(id, ctx, r.ns, r.name, names.length > 1 ? names[0] : "") });
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const shown = useMemo(() => (table?.rows || []).filter((r) => !filter || `${r.ns} ${r.name} ${r.cells.join(" ")}`.toLowerCase().includes(filter.toLowerCase())), [table, filter]);
  const attention = (table?.rows || []).filter((r) => r.state === "bad").length;
  const hasUsage = Object.keys(usage).length > 0;

  const actions = (r: KubeRow): ReactNode => {
    const off = busy === `${r.ns}/${r.name}`;
    const target = `${r.ns ? `${r.ns}/` : ""}${r.name}`;
    const describeBtn = (
      <button className="btn sm ghost" onClick={() => setDescribe(r)}>
        Describe
      </button>
    );
    switch (tab) {
      case "pods":
        return (
          <>
            <button className="btn sm ghost" onClick={() => setLogs(r)}>
              Logs
            </button>
            {describeBtn}
            {r.cells[1] === "Running" && (
              <button className="btn sm ghost" onClick={() => shell(r)} title="Open a shell in this pod in the Terminal">
                Shell
              </button>
            )}
            <button className="btn sm" disabled={off} onClick={() => ask(`Delete pod ${r.name}?`, <p>The pod is deleted. If a deployment or similar controller owns it, a new pod is started in its place, so this is how you restart one pod. A pod with no owner is gone for good.</p>, "Delete", () => act(r, "delete", "deleted"))}>
              Delete
            </button>
          </>
        );
      case "deployments":
      case "statefulsets":
      case "daemonsets":
        return (
          <>
            {describeBtn}
            {tab !== "daemonsets" && (
              <button className="btn sm" disabled={off} onClick={() => setScaling({ row: r, n: r.cells[0].split("/")[1] || "1" })}>
                Scale
              </button>
            )}
            <button className="btn sm" disabled={off} onClick={() => ask(`Restart ${r.name}?`, <p>Its pods are replaced one by one (a rolling restart), so the service keeps running while it happens.</p>, "Restart", () => act(r, "restart", "restarting"))}>
              Restart
            </button>
            {tab === "deployments" && (
              <button className="btn sm ghost" disabled={off} onClick={() => ask(`Roll back ${r.name}?`, <p>Goes back to the previous revision of this deployment. Replaces its pods the same rolling way.</p>, "Roll back", () => act(r, "undo", "rolled back"))}>
                Roll back
              </button>
            )}
          </>
        );
      case "jobs":
        return (
          <>
            {describeBtn}
            <button className="btn sm ghost" disabled={off} onClick={() => ask(`Delete job ${r.name}?`, <p>The job and the pods it started are deleted, with their logs.</p>, "Delete", () => act(r, "delete", "deleted"))}>
              Delete
            </button>
          </>
        );
      case "cronjobs":
        return (
          <>
            {describeBtn}
            <button className="btn sm" disabled={off} onClick={() => ask(`Run ${r.name} now?`, <p>Starts one extra job from this schedule right away. The schedule itself is unchanged.</p>, "Run now", () => act(r, "trigger", "started"))}>
              Run now
            </button>
            <button className="btn sm ghost" disabled={off} onClick={() => act(r, r.cells[1] === "yes" ? "resume" : "suspend", r.cells[1] === "yes" ? "resumed" : "suspended")}>
              {r.cells[1] === "yes" ? "Resume" : "Suspend"}
            </button>
          </>
        );
      case "nodes": {
        const cordoned = r.cells[0].includes("SchedulingDisabled");
        return (
          <>
            {describeBtn}
            {cordoned ? (
              <button className="btn sm" disabled={off} onClick={() => act(r, "uncordon", "accepts new pods again")}>
                Uncordon
              </button>
            ) : (
              <button className="btn sm" disabled={off} onClick={() => ask(`Cordon ${target}?`, <p>No new pods are placed on this node. Pods already running on it are not touched.</p>, "Cordon", () => act(r, "cordon", "cordoned"))}>
                Cordon
              </button>
            )}
          </>
        );
      }
      case "events":
        return null;
      default:
        return describeBtn;
    }
  };

  if (!status) return <div className="page svc-page"><p className="hint">Looking for Kubernetes on this server…</p></div>;
  if (!status.installed)
    return (
      <div className="page svc-page">
        <div className="empty-state">
          <UiIcon name="services" size={28} />
          <h3>Kubernetes is not set up on this server</h3>
          <p>This app uses kubectl on the server (also k3s and MicroK8s). Install one of them and set up a cluster, or copy a kubeconfig to ~/.kube/config for a cluster the server can reach.</p>
          <button className="btn" onClick={() => void loadStatus()}>
            Check again
          </button>
        </div>
      </div>
    );
  if (status.error)
    return (
      <div className="page svc-page">
        <div className="empty-state">
          <UiIcon name="shield" size={28} />
          <h3>The cluster is not answering</h3>
          <p>{status.error}</p>
          <button className="btn" onClick={() => void loadStatus()}>
            Check again
          </button>
        </div>
      </div>
    );

  return (
    <div className="page svc-page">
      <div className="chips">
        <div className="chip">
          <b>{table?.rows.length ?? "–"}</b> {tab}
        </div>
        <div className={`chip ${attention ? "bad" : ""}`}>
          <b>{attention}</b> need attention
        </div>
        <span className="grow" />
        <span className="muted small">{status.version}</span>
      </div>

      <div className="toolbar">
        {status.contexts.length > 1 && (
          <select className="kb-select" value={ctx} onChange={(e) => (setCtx(e.target.value), setNs("all"))} title="Cluster (kubeconfig context)">
            <option value="">{status.current ? `${status.current} (current)` : "Default cluster"}</option>
            {status.contexts.filter((c) => c !== status.current).map((c) => (
              <option key={c} value={c}>
                {c}
              </option>
            ))}
          </select>
        )}
        {namespaced && (
          <select className="kb-select" value={ns} onChange={(e) => setNs(e.target.value)} title="Namespace">
            <option value="all">All namespaces</option>
            {namespaces.map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        )}
        <input className="dk-search" placeholder="Search" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <span className="grow" />
        <button className="btn sm ghost" onClick={() => void load()}>
          Refresh
        </button>
      </div>
      <div className="seg kb-tabs">
        {TABS.map(([k, label]) => (
          <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {label}
          </button>
        ))}
      </div>

      {err && <div className="error-box">{err}</div>}
      {!table && !err && <p className="hint">Loading…</p>}
      {table && (
        <div className="kb-wrap">
          <table className="kb-table">
            <thead>
              <tr>
                <th />
                <th>{tab === "events" ? "Object" : "Name"}</th>
                {namespaced && ns === "all" && <th>Namespace</th>}
                {table.headers.map((h) => (
                  <th key={h}>{h}</th>
                ))}
                {hasUsage && (
                  <>
                    <th>CPU</th>
                    <th>Memory</th>
                  </>
                )}
                <th>Age</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {shown.length === 0 && (
                <tr>
                  <td colSpan={20} className="empty">
                    {table.rows.length ? "Nothing matches." : tab === "events" ? "No events." : `No ${tab} here.`}
                  </td>
                </tr>
              )}
              {shown.map((r, i) => {
                const u = usage[`${r.ns}/${r.name}`];
                return (
                  <tr key={`${r.ns}/${r.name}/${i}`}>
                    <td>
                      <span className={`dot ${r.state}`} />
                    </td>
                    <td className="mono kb-name">{r.name}</td>
                    {namespaced && ns === "all" && <td className="muted">{r.ns}</td>}
                    {r.cells.map((c, j) => (
                      <td key={j} className={`${j === table.headers.length - 1 && tab === "events" ? "kb-msg" : ""}`} title={c}>
                        {c}
                      </td>
                    ))}
                    {hasUsage && (
                      <>
                        <td>{u?.cpu ?? ""}</td>
                        <td>{u?.mem ?? ""}</td>
                      </>
                    )}
                    <td className="muted">{age(r.created)}</td>
                    <td className="kb-actions">{actions(r)}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {logs && <LogsDialog id={id} ctx={ctx} row={logs} onClose={() => setLogs(null)} />}
      {describe && <DescribeDialog id={id} ctx={ctx} kind={tab} row={describe} onClose={() => setDescribe(null)} />}

      {scaling && (
        <Modal
          title={`Scale ${scaling.row.name}`}
          onClose={() => setScaling(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setScaling(null)}>
                Cancel
              </button>
              <button
                className="btn primary"
                disabled={!/^\d{1,4}$/.test(scaling.n) || Number(scaling.n) > 1000}
                onClick={() => {
                  const s = scaling;
                  setScaling(null);
                  void act(s.row, "scale", `scaled to ${s.n}`, Number(s.n));
                }}
              >
                Scale
              </button>
            </>
          }
        >
          <p>How many pods should run? Currently {scaling.row.cells[0]}. Setting 0 stops them all until you scale back up.</p>
          <input autoFocus value={scaling.n} inputMode="numeric" onChange={(e) => setScaling({ ...scaling, n: e.target.value })} />
        </Modal>
      )}

      {confirm && (
        <Modal
          title={confirm.title}
          onClose={() => setConfirm(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setConfirm(null)}>
                Cancel
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  const c = confirm;
                  setConfirm(null);
                  void c.run();
                }}
              >
                {confirm.label}
              </button>
            </>
          }
        >
          {confirm.body}
        </Modal>
      )}
    </div>
  );
}

function LogsDialog({ id, ctx, row, onClose }: { id: string; ctx: string; row: KubeRow; onClose: () => void }) {
  const [text, setText] = useState("Loading…");
  const [tail, setTail] = useState(300);
  const [follow, setFollow] = useState(true);
  const [previous, setPrevious] = useState(false);
  const [containers, setContainers] = useState<string[]>([]);
  const [container, setContainer] = useState("");
  const box = useRef<HTMLPreElement>(null);

  useEffect(() => {
    api.kubeContainers(id, ctx, row.ns, row.name).then((l) => (setContainers(l), l.length > 1 && setContainer(l[0]))).catch(() => {});
  }, [id, ctx, row]);

  useEffect(() => {
    let stop = false;
    const load = () =>
      api
        .kubeLogs(id, ctx, row.ns, row.name, container, tail, previous)
        .then((t) => {
          if (stop) return;
          setText(t.trim() || "(no output yet)");
          requestAnimationFrame(() => box.current && (box.current.scrollTop = box.current.scrollHeight));
        })
        .catch((e) => !stop && setText(errText(e)));
    void load();
    const t = follow && !previous ? setInterval(load, 3000) : undefined;
    return () => {
      stop = true;
      if (t) clearInterval(t);
    };
  }, [id, ctx, row, container, tail, previous, follow]);

  return (
    <Modal
      title={`Logs · ${row.name}`}
      onClose={onClose}
      wide
      footer={
        <>
          {containers.length > 1 && (
            <select className="dk-tail" value={container} onChange={(e) => setContainer(e.target.value)}>
              {containers.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          )}
          <label className="dk-opt">
            <input type="checkbox" checked={follow} disabled={previous} onChange={(e) => setFollow(e.target.checked)} /> Keep updating
          </label>
          <label className="dk-opt" title="The log of the container before its last restart">
            <input type="checkbox" checked={previous} onChange={(e) => setPrevious(e.target.checked)} /> Before restart
          </label>
          <select className="dk-tail" value={tail} onChange={(e) => setTail(Number(e.target.value))}>
            {[100, 300, 1000, 2000].map((n) => (
              <option key={n} value={n}>
                last {n} lines
              </option>
            ))}
          </select>
          <span className="grow" />
          <button className="btn" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <pre ref={box} className="dk-log">
        {text}
      </pre>
    </Modal>
  );
}

function DescribeDialog({ id, ctx, kind, row, onClose }: { id: string; ctx: string; kind: Kind; row: KubeRow; onClose: () => void }) {
  const [text, setText] = useState("Loading…");
  useEffect(() => {
    api.kubeDescribe(id, ctx, row.ns, kind, row.name).then(setText).catch((e) => setText(errText(e)));
  }, [id, ctx, kind, row]);
  return (
    <Modal title={`${row.name}`} onClose={onClose} wide footer={<><span className="muted small grow">Values of variables that look like passwords, keys or tokens are hidden.</span><button className="btn" onClick={onClose}>Close</button></>}>
      <pre className="dk-log">{text}</pre>
    </Modal>
  );
}
