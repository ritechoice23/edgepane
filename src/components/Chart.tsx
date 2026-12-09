import { useMemo, useRef, useState } from "react";
import type { PointerEvent } from "react";
import { dateTime } from "../lib/format.ts";

const W = 600;

/** One sample: `t` is unix seconds; every other key is a numeric (or missing/null) series value. */
export interface ChartRow {
  t: number;
  [key: string]: number | null | undefined;
}

export interface ChartSeries {
  key: string;
  color: string;
  label: string;
}

export interface ChartProps {
  rows: ChartRow[];
  series: ChartSeries[];
  h?: number;
  max?: number;
  fmt?: (v: number) => string;
}

type Pt = [number, number];

/** Break the series into runs of consecutive numbers so gaps (no data) stay gaps. */
function runs(rows: ChartRow[], key: string, x: (t: number) => number, y: (v: number) => number): Pt[][] {
  const out: Pt[][] = [];
  let cur: Pt[] = [];
  for (const r of rows) {
    const v = r[key];
    if (typeof v === "number") cur.push([x(r.t), y(v)]);
    else if (cur.length) (out.push(cur), (cur = []));
  }
  if (cur.length) out.push(cur);
  return out;
}

const line = (pts: Pt[]) => pts.map(([a, b], i) => `${i ? "L" : "M"}${a.toFixed(1)} ${b.toFixed(1)}`).join("");

/**
 * Small time-series chart. `series` = [{ key, color, label }]; the first series is filled.
 * `max` fixes the top of the scale (e.g. 100 for percentages); otherwise it follows the data.
 */
export default function Chart({ rows, series, h = 96, max, fmt = (v) => String(v) }: ChartProps) {
  const [hover, setHover] = useState<{ i: number; f: number } | null>(null);
  const box = useRef<HTMLDivElement>(null);

  const geo = useMemo(() => {
    if (!rows.length) return null;
    const t0 = rows[0].t, t1 = rows[rows.length - 1].t || t0 + 1;
    const top = max ?? Math.max(1, ...rows.flatMap((r) => series.map((s) => r[s.key] ?? 0))) * 1.15;
    const x = (t: number) => ((t - t0) / Math.max(1, t1 - t0)) * W;
    const y = (v: number) => h - 2 - (Math.min(v, top) / top) * (h - 6);
    return { x, y, top, paths: series.map((s) => runs(rows, s.key, x, y)) };
  }, [rows, series, h, max]);

  if (!geo) return <div className="chart empty" style={{ height: h }}>No data yet</div>;

  const move = (e: PointerEvent<HTMLDivElement>) => {
    const r = box.current!.getBoundingClientRect(); // only fires while mounted
    const f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const t = rows[0].t + f * (rows[rows.length - 1].t - rows[0].t);
    let best = 0;
    for (let i = 1; i < rows.length; i++) if (Math.abs(rows[i].t - t) < Math.abs(rows[best].t - t)) best = i;
    setHover({ i: best, f: (geo.x(rows[best].t) / W) });
  };
  const hr = hover && rows[hover.i];

  return (
    <div className="chart" ref={box} style={{ height: h }} onPointerMove={move} onPointerLeave={() => setHover(null)}>
      <svg viewBox={`0 0 ${W} ${h}`} preserveAspectRatio="none" width="100%" height="100%">
        {[0.5].map((f) => (
          <line key={f} x1="0" x2={W} y1={h * f} y2={h * f} className="grid" vectorEffect="non-scaling-stroke" />
        ))}
        {series.map((s, si) =>
          geo.paths[si].map((pts, k) => (
            <g key={`${s.key}${k}`}>
              {si === 0 && pts.length > 1 && <path d={`${line(pts)}L${pts[pts.length - 1][0].toFixed(1)} ${h}L${pts[0][0].toFixed(1)} ${h}Z`} fill={s.color} opacity="0.14" />}
              <path d={line(pts)} fill="none" stroke={s.color} strokeWidth="1.6" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
              {pts.length === 1 && <circle cx={pts[0][0]} cy={pts[0][1]} r="2" fill={s.color} />}
            </g>
          ))
        )}
      </svg>
      {hr && (
        <>
          <i className="cursor" style={{ left: `${hover.f * 100}%` }} />
          <div className="tip" style={{ left: `${Math.min(80, Math.max(2, hover.f * 100))}%` }}>
            <b>{dateTime(hr.t)}</b>
            {series.map((s) => (
              <span key={s.key}>
                <i style={{ background: s.color }} />
                {s.label}: {typeof hr[s.key] === "number" ? fmt(hr[s.key] as number) : "–"}
              </span>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
