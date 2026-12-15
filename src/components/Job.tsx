import { filterOutput, outputStages } from "../lib/siteOutput.ts";
import { useEffect, useRef, useState } from "react";
import { api, errText, listen, uid } from "../api.ts";
import type { JobFix } from "../types/manage.ts";

/** `job-output` event payload. */
interface JobOutputPayload {
  job: string;
  data: string;
}

/** `job-done` event payload. */
interface JobDonePayload {
  job: string;
  code: number;
  error?: string | null;
}

export interface JobState<M = unknown> {
  title: string;
  text: string;
  done: boolean;
  /** exit code; -1 when the command could not even be started */
  code?: number;
  meta?: M;
}

type Begin = (jobId: string) => Promise<unknown>;

export interface UseJob<M = unknown> {
  job: JobState<M> | null;
  running: boolean;
  /** `begin(jobId)` must kick off the backend command. */
  start: (title: string, begin: Begin, meta?: M, retryable?: boolean) => Promise<void>;
  dismiss: () => void;
  /** Spread onto `<JobPanel>`: the job plus, when the hook knows the server, the fixes for a failed package job. */
  panel: JobPanelProps;
}

export interface JobPanelProps {
  output?: { mode: "compact" | "normal" | "expanded"; resize: (mode: "compact" | "normal" | "expanded") => void; copy: (text: string) => void; archived?: boolean };
  job: JobState | null;
  onDismiss: () => void;
  /** Known package-manager failures found in the log of a failed job. */
  fixes?: JobFix[];
  /** Runs the fix, then the failed job again. */
  onFix?: (fix: JobFix) => void;
}

interface Started<M> {
  title: string;
  begin: Begin;
  meta?: M;
}

/**
 * Streams a long-running remote job (job-output / job-done events) into component state.
 *
 * With a `serverId`, a failed job's log is checked for known package-manager problems (a repository that
 * changed its details, a held lock, an interrupted dpkg, ...). `panel.fixes` then lists what can be repaired,
 * and `panel.onFix` repairs it and re-runs the job that failed.
 */
export function useJob<M = unknown>(onDone?: (ok: boolean) => void, serverId?: string): UseJob<M> {
  const [job, setJob] = useState<JobState<M> | null>(null);
  const [fixes, setFixes] = useState<JobFix[]>([]);
  const idRef = useRef<string | null>(null);
  const textRef = useRef("");
  const lastRef = useRef<Started<M> | null>(null); // the last job the user started, not a repair step
  const waitRef = useRef<((ok: boolean) => void) | null>(null);
  const quietRef = useRef(false); // a repair step: its result is not reported through onDone
  const doneRef = useRef(onDone);
  doneRef.current = onDone;
  const serverRef = useRef(serverId);
  serverRef.current = serverId;

  /** One place a job ends, whether the backend said so or never started it. */
  const finish = (jobId: string, code: number, extra: string) => {
    if (jobId !== idRef.current) return;
    textRef.current += extra;
    const text = textRef.current;
    setJob((j) => j && { ...j, done: true, code, text });
    waitRef.current?.(code === 0);
    waitRef.current = null;
    if (code === 0 && !quietRef.current) lastRef.current = null;
    if (lastRef.current && code !== 0 && serverRef.current && !quietRef.current) {
      api
        .jobDiagnose(text)
        .then((f) => jobId === idRef.current && setFixes(f))
        .catch(() => {});
    }
    if (!quietRef.current) doneRef.current?.(code === 0);
  };

  useEffect(() => {
    const subs = [
      listen<JobOutputPayload>("job-output", (e) => {
        if (e.payload.job !== idRef.current) return;
        textRef.current += e.payload.data;
        const text = textRef.current;
        setJob((j) => j && { ...j, text });
      }),
      listen<JobDonePayload>("job-done", (e) => {
        const p = e.payload;
        finish(p.job, p.code, p.error ? `\n${p.error}\n` : "");
      }),
    ];
    return () => subs.forEach((s) => s.then((un) => un()));
    // finish only reads refs, so the listeners never go stale
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Runs one job and resolves with whether it succeeded. */
  const run = (title: string, begin: Begin, meta: M | undefined, quiet: boolean) =>
    new Promise<boolean>((resolve) => {
      const id = uid();
      idRef.current = id;
      textRef.current = "";
      quietRef.current = quiet;
      waitRef.current = resolve;
      setFixes([]);
      setJob({ title, text: "", done: false, meta });
      begin(id).catch((e) => finish(id, -1, errText(e)));
    });

  const start: UseJob<M>["start"] = async (title, begin, meta, retryable = true) => {
    lastRef.current = retryable ? { title, begin, meta } : null;
    await run(title, begin, meta, false);
  };

  const onFix = async (fix: JobFix) => {
    const id = serverRef.current;
    const again = lastRef.current;
    if (!id || !again) return;
    const offered = fixes;
    const ok = await run(`Fixing: ${fix.title}`, (jid) => api.jobFix(id, jid, fix.id, fix.target), undefined, true);
    if (!ok) {
      setFixes(offered); // keep the offer, so the user can try again once they have read why it failed
      return;
    }
    await run(again.title, again.begin, again.meta, false);
  };

  const dismiss = () => {
    lastRef.current = null;
    textRef.current = "";
    setJob(null);
    setFixes([]);
  };

  return {
    job,
    running: !!job && !job.done,
    start,
    dismiss,
    panel: { job: job as JobState | null, onDismiss: dismiss, fixes, onFix: serverId ? onFix : undefined },
  };
}

export function JobPanel({ job, onDismiss, fixes, onFix, output }: JobPanelProps) {
  const ref = useRef<HTMLPreElement>(null);
  const [query, setQuery] = useState("");
  const [issues, setIssues] = useState(false);
  const [follow, setFollow] = useState(true);
  const [stage, setStage] = useState("");
  useEffect(() => {
    setQuery("");
    setStage("");
    setIssues(false);
    setFollow(true);
  }, [job?.title]);
  useEffect(() => {
    if (ref.current && follow && output?.mode !== "compact") ref.current.scrollTop = ref.current.scrollHeight;
  }, [job?.text, follow, output?.mode]);
  if (!job) return null;
  const stages = output ? outputStages(job.text) : [];
  const visible = output ? filterOutput(job.text, query, issues, stages.includes(stage) ? stage : "") : job.text;
  const failed = job.done && job.code !== 0;
  return (
    <div className="job">
      <div className="job-head">
        {!job.done && <i className="spin" />}
        <b title={job.title}>{job.title}</b>
        <span className={`pill ${!job.done ? "" : job.code === 0 ? "ok" : "bad"}`}>
          {output?.archived ? "Saved log" : !job.done ? (output ? "Live" : "Working") : job.code === 0 ? "Completed" : "Failed (" + job.code + ")"}

        </span>
        <span className="grow" />
        {output && <>
          {output.mode !== "compact" && <>
            {!job.done && <button className="btn sm ghost" aria-pressed={follow} onClick={() => setFollow(!follow)}>{follow ? "Pause scroll" : "Follow live"}</button>}
            <button className="btn sm ghost" disabled={!visible} onClick={() => output.copy(visible)}>Copy</button>
            <button className="btn sm ghost" onClick={() => output.resize(output.mode === "expanded" ? "normal" : "expanded")}>{output.mode === "expanded" ? "Restore" : "Expand"}</button>
          </>}
          <button className="btn sm ghost" onClick={() => output.resize(output.mode === "compact" ? "normal" : "compact")}>{output.mode === "compact" ? "Show output" : "Collapse"}</button>
        </>}
        {job.done && (
          <button className="btn sm ghost" onClick={onDismiss}>
            Dismiss
          </button>
        )}
      </div>
      {output && output.mode !== "compact" && <div className="dp-log-filter">
        {!!stages.length && <select aria-label="Filter by stage" value={stages.includes(stage) ? stage : ""} onChange={e => setStage(e.target.value)}>
          <option value="">All stages</option>
          {stages.map(name => <option key={name} value={name}>{name.replaceAll("_", " ")}</option>)}
        </select>}
        <input type="search" placeholder="Filter output" aria-label="Filter output" value={query} onChange={e => setQuery(e.target.value)} />
        <button className="btn sm" aria-pressed={issues} onClick={() => setIssues(!issues)}>{issues ? "Show all" : "Errors & warnings"}</button>
        <button className="btn sm ghost" disabled={!visible} onClick={() => {
          const url = URL.createObjectURL(new Blob([visible], { type: "text/plain" }));
          const link = document.createElement("a");
          link.download = "website-output.log";
          link.href = url;
          link.click();
          setTimeout(() => URL.revokeObjectURL(url), 5000);
        }}>Export</button>
      </div>}
      <pre className="log term-log" ref={ref} tabIndex={output ? 0 : undefined} onScroll={output && !job.done ? e => {
        const el = e.currentTarget;
        if (el.scrollHeight - el.scrollTop - el.clientHeight > 8) setFollow(false);
      } : undefined}>
        {visible || (query || issues || stage ? "No matching lines" : output && !job.done ? "Waiting for output..." : "")}
      </pre>
      {failed && onFix && !!fixes?.length && (
        <div className="job-fixes">
          <div className="job-fixes-head">This can be fixed from here</div>
          {fixes.map((f) => (
            <div className="job-fix" key={`${f.id}|${f.target ?? ""}`}>
              <div className="grow">
                <b>{f.title}</b>
                <div className="muted small">{f.detail}</div>
              </div>
              <button className="btn primary sm" onClick={() => onFix(f)}>
                Fix and retry
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
