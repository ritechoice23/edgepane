import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { KillSignal, MonProc, SystemInfo } from "../types/core.ts";

/** A process row plus the CPU % computed from two snapshots. */
interface ProcRow extends MonProc {
  cpu: number;
}

interface CoreLoad {
  user: number;
  nice: number;
  sys: number;
  total: number;
}

interface MemView {
  total: number;
  used: number;
  buffers: number;
  cache: number;
  swapTotal: number;
  swapUsed: number;
}

interface MonView {
  agg: CoreLoad;
  cores: CoreLoad[];
  mem: MemView;
  load: string[];
  uptime: number;
  hz: number;
  procs: ProcRow[];
  threads: number;
  running: number;
}

/** The previous snapshot, kept to diff against. */
interface PrevSample {
  uptime: number;
  cpu: number[][];
  ticks: Map<number, number>;
}

type SortKey = "pid" | "user" | "pri" | "ni" | "virt" | "res" | "state" | "cpu" | "mem" | "ticks" | "cmd";

const HISTORY = 90;
const MAX_ROWS = 400;

const fmtK = (k: number) => (k < 1024 ? `${k}K` : k < 1048576 ? `${(k / 1024).toFixed(k < 10240 ? 1 : 0)}M` : `${(k / 1048576).toFixed(1)}G`);
const fmtMem = (k: number) => (k < 1048576 ? `${(k / 1024).toFixed(0)}M` : `${(k / 1048576).toFixed(2)}G`);
const fmtUp = (s: number) => {
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d ? `${d}d ${h}h ${m}m` : h ? `${h}h ${m}m` : `${m}m ${Math.floor(s % 60)}s`;
};
const fmtTime = (ticks: number, hz: number) => {
  const s = ticks / hz;
  return `${Math.floor(s / 60)}:${(s % 60).toFixed(2).padStart(5, "0")}`;
};

const SIGNALS: [KillSignal, string, string][] = [
  ["TERM", "SIGTERM", "Ask the process to exit cleanly"],
  ["KILL", "SIGKILL", "Force it to stop immediately"],
  ["HUP", "SIGHUP", "Hang up / reload config"],
  ["INT", "SIGINT", "Interrupt (like Ctrl+C)"],
  ["STOP", "SIGSTOP", "Pause the process"],
  ["CONT", "SIGCONT", "Resume a paused process"],
];

/** Stacked horizontal meter, htop style. */
function Meter({ label, segs, text, hot }: { label: string | number; segs: { pct: number; color: string }[]; text: string; hot?: boolean }) {
  return (
    <div className="mon-meter">
      <span className="meter-label">{label}</span>
      <div className="meter-track">
        {segs.map((s, i) => (
          <div key={i} className="meter-seg" style={{ width: `${Math.max(0, Math.min(100, s.pct))}%`, background: s.color }} />
        ))}
      </div>
      <span className={`meter-text ${hot ? "hot" : ""}`}>{text}</span>
    </div>
  );
}

/** Columns for the core meters: few cores stay in two columns, many cores spread across the width. */
function coreColumns(n: number): number {
  return n <= 2 ? 1 : n <= 8 ? 2 : n <= 18 ? 3 : n <= 32 ? 4 : 6;
}

function Spark({ data, color, max = 100 }: { data: number[]; color: string; max?: number }) {
  const W = 300, H = 56;
  const pts = data.map((v, i) => [(i / (HISTORY - 1)) * W, H - (Math.min(v, max) / max) * (H - 4) - 2]);
  const off = HISTORY - data.length;
  const shifted = pts.map(([x, y]) => [x + (off / (HISTORY - 1)) * W, y]);
  const line = shifted.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`).join(" ");
  const area = shifted.length ? `${line} L${shifted[shifted.length - 1][0].toFixed(1)},${H} L${shifted[0][0].toFixed(1)},${H} Z` : "";
  return (
    <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none">
      <defs>
        <linearGradient id={`g-${color}`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor={`var(${color})`} stopOpacity="0.5" />
          <stop offset="100%" stopColor={`var(${color})`} stopOpacity="0.02" />
        </linearGradient>
      </defs>
      <path d={area} fill={`url(#g-${color})`} />
      <path d={line} fill="none" stroke={`var(${color})`} strokeWidth="1.6" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
    </svg>
  );
}

const COLS: { k: SortKey; label: string; num?: boolean }[] = [
  { k: "pid", label: "PID", num: true },
  { k: "user", label: "USER" },
  { k: "pri", label: "PRI", num: true },
  { k: "ni", label: "NI", num: true },
  { k: "virt", label: "VIRT", num: true },
  { k: "res", label: "RES", num: true },
  { k: "state", label: "S" },
  { k: "cpu", label: "CPU%", num: true },
  { k: "mem", label: "MEM%", num: true },
  { k: "ticks", label: "TIME+", num: true },
  { k: "cmd", label: "Command" },
];

export default function Monitor({ session, elevated, active, focused }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [data, setData] = useState<MonView | null>(null);
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [error, setError] = useState("");
  const [paused, setPaused] = useState(false);
  const [every, setEvery] = useState(2000);
  const [q, setQ] = useState("");
  const [kernel, setKernel] = useState(false);
  const [sort, setSort] = useState<{ k: SortKey; dir: number }>({ k: "cpu", dir: -1 });
  const [selPid, setSelPid] = useState<number | null>(null);
  const [kill, setKill] = useState<ProcRow | null>(null);
  const [cpuHist, setCpuHist] = useState<number[]>([]);
  const [memHist, setMemHist] = useState<number[]>([]);
  const prev = useRef<PrevSample | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);

  useEffect(() => {
    api.systemInfo(id).then(setInfo).catch(() => {});
  }, [id]);

  const tick = useCallback(async () => {
    try {
      const s = await api.snapshot(id);
      const p = prev.current;
      const dt = p ? s.uptime - p.uptime : 0;

      // per-core CPU split from /proc/stat deltas
      const cores = s.cpu.map((row, i) => {
        const o = p?.cpu[i];
        if (!o) return { user: 0, nice: 0, sys: 0, total: 0 };
        const d = row.map((v, k) => v - (o[k] || 0));
        const sum = d.reduce((a, b) => a + b, 0) || 1;
        return {
          user: (d[0] / sum) * 100,
          nice: (d[1] / sum) * 100,
          sys: ((d[2] + d[5] + d[6] + (d[7] || 0)) / sum) * 100,
          total: ((sum - d[3] - d[4]) / sum) * 100,
        };
      });

      const m = s.mem;
      const total = m.MemTotal || 1;
      const cache = (m.Cached || 0) + (m.SReclaimable || 0) - (m.Shmem || 0);
      const buffers = m.Buffers || 0;
      const used = Math.max(0, total - (m.MemFree || 0) - buffers - cache);
      const mem = { total, used, buffers, cache, swapTotal: m.SwapTotal || 0, swapUsed: (m.SwapTotal || 0) - (m.SwapFree || 0) };

      const prevTicks = p?.ticks;
      const procs = s.procs.map((pr) => {
        const before = prevTicks?.get(pr.pid);
        const cpu = dt > 0 && before != null ? Math.max(0, ((pr.ticks - before) / (s.hz * dt)) * 100) : 0;
        return { ...pr, cpu };
      });

      prev.current = { uptime: s.uptime, cpu: s.cpu, ticks: new Map(s.procs.map((pr) => [pr.pid, pr.ticks])) };

      const view: MonView = {
        agg: cores[0] || { user: 0, nice: 0, sys: 0, total: 0 },
        cores: cores.slice(1),
        mem,
        load: s.load,
        uptime: s.uptime,
        hz: s.hz,
        procs,
        threads: s.procs.reduce((a, b) => a + b.threads, 0),
        running: s.procs.filter((x) => x.state.startsWith("R")).length,
      };
      setData(view);
      setError("");
      if (dt > 0) {
        setCpuHist((h) => [...h, view.agg.total].slice(-HISTORY));
        setMemHist((h) => [...h, (used / total) * 100].slice(-HISTORY));
      }
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  // First sample has no baseline, so take a second one quickly.
  useEffect(() => {
    if (!active || paused) return;
    let stop = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const loop = async (delay: number) => {
      timer = setTimeout(async () => {
        if (stop) return;
        await tick();
        loop(every);
      }, delay);
    };
    loop(prev.current ? every : 0);
    if (!prev.current) setTimeout(() => !stop && tick(), 700);
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [active, paused, every, tick]);

  useEffect(() => {
    if (focused && active) root.current?.focus();
  }, [focused, active]);

  const rows = useMemo(() => {
    if (!data) return [];
    const t = q.trim().toLowerCase();
    let list = data.procs.filter(
      (p) => (kernel || !p.cmd.startsWith("[")) && (!t || p.cmd.toLowerCase().includes(t) || p.user.toLowerCase().includes(t) || String(p.pid).includes(t))
    );
    const { k, dir } = sort;
    list = [...list].sort((a, b) => {
      const x = a[k], y = b[k];
      return (typeof x === "string" && typeof y === "string" ? x.localeCompare(y) : Number(x) - Number(y)) * dir || a.pid - b.pid;
    });
    return list.slice(0, MAX_ROWS);
  }, [data, q, kernel, sort]);

  const selected = rows.find((r) => r.pid === selPid) || null;

  const onSort = (k: SortKey) => setSort((s) => (s.k === k ? { k, dir: -s.dir } : { k, dir: ["cmd", "user", "state"].includes(k) ? 1 : -1 }));

  const doKill = async (sig: KillSignal) => {
    const p = kill;
    setKill(null);
    if (!p) return;
    try {
      await api.killProcess(id, p.pid, sig, elevated);
      toast(`SIG${sig} sent to ${p.pid}`);
      tick();
    } catch (e) {
      toast(errText(e) + (elevated ? "" : " — turn on Sudo to signal other users' processes."), "error");
    }
  };

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    if (target.tagName === "INPUT" || target.tagName === "SELECT") {
      if (e.key === "Escape") (target.blur(), root.current?.focus());
      return;
    }
    const i = rows.findIndex((r) => r.pid === selPid);
    const move = (n: number) => {
      const r = rows[Math.max(0, Math.min(rows.length - 1, n))];
      if (r) {
        setSelPid(r.pid);
        root.current?.querySelector(`[data-pid="${r.pid}"]`)?.scrollIntoView({ block: "nearest" });
      }
    };
    if (e.key === "ArrowDown") (e.preventDefault(), move(i + 1));
    else if (e.key === "ArrowUp") (e.preventDefault(), move(i < 0 ? 0 : i - 1));
    else if (e.key === "PageDown") (e.preventDefault(), move(i + 12));
    else if (e.key === "PageUp") (e.preventDefault(), move(i - 12));
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(rows.length - 1);
    else if (e.key === "/" || e.key === "F3") (e.preventDefault(), search.current?.focus());
    else if ((e.key === "F9" || e.key === "Delete" || e.key === "k") && selected) (e.preventDefault(), setKill(selected));
    else if (e.key === "p" || e.key === " ") (e.preventDefault(), setPaused((v) => !v));
    else if (e.key === "F5") (e.preventDefault(), tick());
  };

  const mem = data?.mem;
  const pct = (v: number, t: number) => (t ? (v / t) * 100 : 0);

  return (
    <div className="mon" tabIndex={0} ref={root} onKeyDown={onKey}>
      <header className="mon-head">
        <div className="mon-title">
          <b>{info?.host || session.label}</b>
          <span className="muted">
            {info ? `${info.os} · ${info.kernel} · ${info.arch}` : ""}
          </span>
        </div>
        <div className="mon-stats">
          <span>
            Tasks <b>{data ? data.procs.length : "–"}</b>
            <i className="muted">, {data ? data.threads : "–"} thr, </i>
            <b className="run">{data ? data.running : "–"}</b> <i className="muted">running</i>
          </span>
          <span>
            Load <b>{data ? data.load.join("  ") : "–"}</b>
          </span>
          <span>
            Uptime <b>{data ? fmtUp(data.uptime) : "–"}</b>
          </span>
        </div>
      </header>

      {error && <div className="error-box" style={{ margin: "8px 14px" }}>{error}</div>}

      <section className="mon-top">
        <div className="mon-meters">
          <div className="mon-cpu">
          <div className="mon-cores" style={{ "--cols": coreColumns(data?.cores.length ?? 0) } as CSSProperties}>
            {data?.cores.map((c, i) => (
              <Meter
                key={i}
                label={i}
                hot={c.total > 85}
                text={c.total >= 0.5 ? `${c.total.toFixed(0)}%` : ""}
                segs={[
                  { pct: c.user, color: "var(--m-user)" },
                  { pct: c.nice, color: "var(--m-nice)" },
                  { pct: c.sys, color: "var(--m-sys)" },
                ]}
              />
            ))}
          </div>
          <div className="legend">
            <i style={{ background: "var(--m-user)" }} /> user <i style={{ background: "var(--m-nice)" }} /> nice <i style={{ background: "var(--m-sys)" }} /> system
          </div>
          </div>
          {mem && (
            <div className="mon-mem">
              <Meter
                label="Mem"
                text={`${fmtMem(mem.used + mem.buffers + mem.cache)} / ${fmtMem(mem.total)}`}
                hot={pct(mem.used, mem.total) > 90}
                segs={[
                  { pct: pct(mem.used, mem.total), color: "var(--m-user)" },
                  { pct: pct(mem.buffers, mem.total), color: "var(--m-buf)" },
                  { pct: pct(mem.cache, mem.total), color: "var(--m-cache)" },
                ]}
              />
              <Meter
                label="Swp"
                text={mem.swapTotal ? `${fmtMem(mem.swapUsed)} / ${fmtMem(mem.swapTotal)}` : "none"}
                segs={[{ pct: pct(mem.swapUsed, mem.swapTotal), color: "var(--m-sys)" }]}
              />
              <div className="legend">
                <i style={{ background: "var(--m-user)" }} /> used <i style={{ background: "var(--m-buf)" }} /> buffers <i style={{ background: "var(--m-cache)" }} /> cache
              </div>
            </div>
          )}
        </div>

        <div className="mon-graphs">
          <div className="graph">
            <div className="graph-h">
              <span>CPU</span>
              <b>{data ? `${data.agg.total.toFixed(0)}%` : "–"}</b>
            </div>
            <Spark data={cpuHist} color="--m-user" />
          </div>
          <div className="graph">
            <div className="graph-h">
              <span>Memory</span>
              <b>{mem ? `${pct(mem.used, mem.total).toFixed(0)}%` : "–"}</b>
            </div>
            <Spark data={memHist} color="--m-nice" />
          </div>
        </div>
      </section>

      <div className="mon-tools">
        <input ref={search} className="search" placeholder="Filter processes  ( / )" value={q} onChange={(e) => setQ(e.target.value)} />
        <label className="chk">
          <input type="checkbox" checked={kernel} onChange={(e) => setKernel(e.target.checked)} /> Kernel threads
        </label>
        <span className="grow" />
        <label className="chk">
          Refresh
          <select value={every} onChange={(e) => setEvery(Number(e.target.value))}>
            <option value={1000}>1 s</option>
            <option value={2000}>2 s</option>
            <option value={5000}>5 s</option>
          </select>
        </label>
        <button className={`btn sm ${paused ? "primary" : ""}`} onClick={() => setPaused((v) => !v)}>
          {paused ? <><UiIcon name="play" size={11} /> Resume</> : <><UiIcon name="pause" size={11} /> Pause</>}
        </button>
      </div>

      <div className="mon-table">
        <table className="ptable">
          <thead>
            <tr>
              {COLS.map((c) => (
                <th key={c.k} className={`${c.num ? "num" : ""} ${sort.k === c.k ? "sorted" : ""}`} onClick={() => onSort(c.k)}>
                  {c.label}
                  {sort.k === c.k && <span className="arrow"><UiIcon name={sort.dir < 0 ? "chevronDown" : "chevronUp"} size={10} stroke={2.4} /></span>}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((p) => {
              const [exe, ...args] = p.cmd.split(" ");
              const name = exe.split("/").pop();
              return (
                <tr key={p.pid} data-pid={p.pid} className={selPid === p.pid ? "sel" : ""} onClick={() => setSelPid(p.pid)} onDoubleClick={() => setKill(p)}>
                  <td className="num">{p.pid}</td>
                  <td className={p.user === "root" ? "u-root" : ""}>{p.user}</td>
                  <td className="num dim">{p.pri}</td>
                  <td className={`num ${Number(p.ni) < 0 ? "u-root" : "dim"}`}>{p.ni}</td>
                  <td className="num dim">{fmtK(p.virt)}</td>
                  <td className="num">{fmtK(p.res)}</td>
                  <td className={`st st-${p.state[0]}`}>{p.state[0]}</td>
                  <td className="num heat" style={{ "--v": `${Math.min(100, p.cpu)}%`, "--c": "var(--m-user)" } as CSSProperties}>
                    <span>{p.cpu.toFixed(1)}</span>
                  </td>
                  <td className="num heat" style={{ "--v": `${Math.min(100, p.mem * 2)}%`, "--c": "var(--m-nice)" } as CSSProperties}>
                    <span>{p.mem.toFixed(1)}</span>
                  </td>
                  <td className="num dim">{fmtTime(p.ticks, data?.hz ?? 1)}</td>
                  <td className="cmd">
                    <b>{name}</b> <span className="dim">{args.join(" ")}</span>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {data && rows.length === 0 && <div className="center muted">No matching processes</div>}
        {!data && !error && <div className="center muted">Reading /proc…</div>}
      </div>

      <footer className="fkeys">
        <button onClick={() => search.current?.focus()}><kbd>/</kbd>Search</button>
        <button onClick={() => onSort("cpu")}><kbd>CPU</kbd>Sort</button>
        <button onClick={() => onSort("mem")}><kbd>MEM</kbd>Sort</button>
        <button disabled={!selected} onClick={() => selected && setKill(selected)}><kbd>F9</kbd>Kill</button>
        <button onClick={() => setPaused((v) => !v)}><kbd>P</kbd>{paused ? "Resume" : "Pause"}</button>
        <span className="grow" />
        <span className="muted">{selected ? `PID ${selected.pid} selected` : "↑ ↓ to select"}</span>
      </footer>

      {kill && (
        <Modal
          title={`Send signal to ${kill.pid}`}
          onClose={() => setKill(null)}
          footer={<button className="btn" onClick={() => setKill(null)}>Cancel</button>}
        >
          <p className="muted small mono">{kill.cmd.slice(0, 120)}</p>
          <div className="sig-list">
            {SIGNALS.map(([sig, name, desc]) => (
              <button key={sig} className={`sig ${sig === "KILL" ? "bad" : ""}`} onClick={() => doKill(sig)}>
                <b>{name}</b>
                <span className="muted small">{desc}</span>
              </button>
            ))}
          </div>
        </Modal>
      )}
    </div>
  );
}
