import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { LogSince } from "../types/security.ts";

const FILES: [string, string][] = [
  ["*", "All logs"], ["", "System journal"], ["/var/log/syslog", "syslog"], ["/var/log/messages", "messages"], ["/var/log/auth.log", "auth.log"], ["/var/log/secure", "secure"],
  ["/var/log/kern.log", "kern.log"], ["/var/log/nginx/error.log", "nginx error"], ["/var/log/nginx/access.log", "nginx access"], ["/var/log/apache2/error.log", "apache error"],
  ["/var/log/httpd/error_log", "httpd error"], ["/var/log/mysql/error.log", "mysql error"], ["/var/log/fail2ban.log", "fail2ban"], ["/var/log/ufw.log", "ufw"], ["/var/log/cron", "cron"],
];
const SINCE: [LogSince, string][] = [["15m", "Last 15 minutes"], ["1h", "Last hour"], ["6h", "Last 6 hours"], ["24h", "Last 24 hours"], ["7d", "Last 7 days"], ["boot", "Since boot"], ["", "Any time"]];

const levelOf = (l: string) => (/\b(error|fail(ed|ure)?|fatal|panic|denied|critical|crit|alert|emerg)\b/i.test(l) ? "err" : /\bwarn(ing)?\b/i.test(l) ? "warn" : "");
const TS = /^(\d{4}-\d\d-\d\dT[\d:]+)\S*\s+/;

const SRC = /^\[([^\]]{1,24})\] /; // "All logs" tags each line with where it came from
const LIMITS = [200, 500, 1000, 2000, 5000, 10000];
const isAll = (f: string) => f === "*";

function Line({ text, q }: { text: string; q: string }) {
  const sm = SRC.exec(text);
  const rest = sm ? text.slice(sm[0].length) : text;
  const m = TS.exec(rest);
  const body = m ? rest.slice(m[0].length) : rest;
  let content: ReactNode = body;
  if (q) {
    const i = body.toLowerCase().indexOf(q.toLowerCase());
    if (i >= 0) content = (<>{body.slice(0, i)}<mark>{body.slice(i, i + q.length)}</mark>{body.slice(i + q.length)}</>);
  }
  return (
    <div className={`ll ${levelOf(body)}`}>
      {sm && <span className="src">{sm[1]}</span>}
      {m && <span className="ts">{m[1].replace("T", " ")}</span>}
      {content}
    </div>
  );
}

export default function Logs({ session, active, elevated, runAs, query, logSources, configPath, setTitle }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [file, setFile] = useState(query?.file ?? "");
  const [unit, setUnit] = useState(query?.unit ?? "");
  const [level, setLevel] = useState("");
  const [since, setSince] = useState<LogSince>(query?.text ? "" : "1h");
  const [text, setText] = useState(query?.text ?? "");
  const [lines, setLines] = useState(500);
  const [live, setLive] = useState(false);
  const [units, setUnits] = useState<string[]>([]);
  const [out, setOut] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [at, setAt] = useState<Date | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const seq = useRef(0);

  // A search hit re-opens this window with a new query: show it.
  useLayoutEffect(() => {
    if (!query) return;
    setLevel("");
    stick.current = true;
    setFile(query.file ?? "");
    setUnit(query.unit ?? "");
    setText(query.text ?? "");
    setSince(query.since ?? (query.text ? "" : "1h"));
  }, [query]);

  useEffect(() => {
    setTitle(file && !isAll(file) ? `Logs: ${file.split("/").pop()}` : unit ? `Logs: ${unit}` : "Logs");
    // The per-window title callback is recreated by Desktop.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file, unit]);

  useEffect(() => {
    api.servicesList(id).then((l) => setUnits(l.map((s) => s.unit))).catch(() => {});
  }, [id]);

  const load = useCallback(async () => {
    const n = ++seq.current;
    setBusy(true);
    try {
      const r = await api.logsQuery(id, { unit: file && !isAll(file) ? "" : unit.trim(), priority: (file && !isAll(file)) || level === "" ? null : Number(level), since: file && !isAll(file) ? "" : since, text: text.trim(), lines, file, sudo: elevated });
      if (n === seq.current) (setOut(r), setErr(""), setAt(new Date()));
    } catch (e) {
      if (n === seq.current) (setErr(errText(e)), setOut(""));
    } finally {
      if (n === seq.current) setBusy(false);
    }
  }, [id, file, unit, level, since, text, lines, elevated, runAs]);

  // Never display or copy the preceding query's data during the debounce period.
  useLayoutEffect(() => {
    seq.current++;
    setOut("");
    setAt(null);
    setErr("");
    setBusy(active);
    return () => { seq.current++; };
  }, [active, load]);

  // Re-query when a filter changes (typing is debounced), and keep polling in live mode.
  useEffect(() => {
    if (!active) return;
    const t = setTimeout(load, 300);
    return () => clearTimeout(t);
  }, [active, load]);
  useEffect(() => {
    if (!active || !live) return;
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [active, live, load]);

  // A config saved beside this window was validated and reloaded: show the newest lines after a moment, so the reload's own entries are there.
  useEffect(() => {
    if (!active || !configPath) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const onSaved = (e: Event) => {
      const details = (e as CustomEvent<{ conn: string; path: string }>).detail;
      if (details?.conn !== id || details.path !== configPath) return;
      stick.current = true;
      clearTimeout(timer);
      timer = setTimeout(load, 800);
    };
    window.addEventListener("edgepane:config-saved", onSaved);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("edgepane:config-saved", onSaved);
    };
  }, [active, configPath, id, load]);

  const rows = useMemo(() => out.split("\n").filter((l) => l.trim() && !l.startsWith("-- ")), [out]);
  const sources = useMemo(() => new Set(rows.map((l) => SRC.exec(l)?.[1]).filter((x) => x && x !== "journal")).size, [rows]);
  const customFile = file && !FILES.some(([value]) => value === file) && !logSources?.some((source) => source.file === file);
  useEffect(() => {
    if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [rows]);

  return (
    <div className="obs">
      <div className="logbar">
        <select value={file} onChange={(e) => setFile(e.target.value)} title="Where to read from">
          {customFile && <option value={file}>{file}</option>}
          {!!logSources?.length && <optgroup label="Website logs">
            {logSources.map((source) => <option key={source.file} value={source.file}>{source.label}: {source.file}</option>)}
          </optgroup>}
          {FILES.filter(([value]) => !logSources?.some((source) => source.file === value)).map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
        {(!file || isAll(file)) && (
          <>
            <input className="q" list="log-units" placeholder="Any service" value={unit} onChange={(e) => setUnit(e.target.value)} />
            <datalist id="log-units">
              {units.map((u) => (
                <option key={u} value={u} />
              ))}
            </datalist>
            <select value={level} onChange={(e) => setLevel(e.target.value)}>
              <option value="">All levels</option>
              <option value="4">Warnings and worse</option>
              <option value="3">Errors and worse</option>
            </select>
            <select value={since} onChange={(e) => setSince(e.target.value as LogSince)}>
              {SINCE.map(([v, l]) => (
                <option key={v} value={v}>
                  {l}
                </option>
              ))}
            </select>
          </>
        )}
        <input className="q" placeholder="Search text…" value={text} onChange={(e) => setText(e.target.value)} />
        <select value={lines} onChange={(e) => setLines(Number(e.target.value))} title="Maximum lines">
          {LIMITS.map((n) => (
            <option key={n} value={n}>
              {n.toLocaleString()} lines{isAll(file) ? " each" : ""}
            </option>
          ))}
        </select>
        <span className="grow" />
        <label className="switch-row small" title="Refresh every 3 seconds">
          <input type="checkbox" checked={live} onChange={(e) => setLive(e.target.checked)} /> Live
        </label>
        <button className="btn sm" onClick={async () => {
          try {
            await navigator.clipboard.writeText(out);
            toast("Copied");
          } catch {
            toast("Could not copy logs to the clipboard.", "error");
          }
        }} disabled={!out}>
          Copy
        </button>
        <button className="btn sm" onClick={load} disabled={busy}>
          Refresh
        </button>
      </div>
      {err && <div className="error-box" style={{ margin: 12 }}>{err}</div>}
      <div
        className="logs-out"
        ref={box}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {busy && !out && <div className="ll muted" role="status">Loading logs...</div>}
        {!err && rows.length === 0 && !busy && <div className="ll" style={{ color: "var(--text-3)" }}>No matching log entries.</div>}
        {rows.map((l, i) => (
          <Line key={i} text={l} q={text.trim()} />
        ))}
      </div>
      <div className="logfoot">
        {live && <span className="live-dot" />}
        <span>{rows.length} line{rows.length === 1 ? "" : "s"}</span>
        {isAll(file) && <span title="The journal and every standard log file on this server. The line limit applies to each source.">· journal + {sources} log file{sources === 1 ? "" : "s"}</span>}
        {lines < LIMITS[LIMITS.length - 1] && rows.length >= lines && (
          <button className="btn sm" onClick={() => setLines(LIMITS.find((n) => n > lines) ?? lines)} disabled={busy}>
            Load more
          </button>
        )}
        <span className="grow" />
        {at && <span>Updated {at.toLocaleTimeString()}</span>}
      </div>
    </div>
  );
}
