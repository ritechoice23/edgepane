import { useEffect, useRef, useState } from "react";
import { errText, listen, uid } from "../api.ts";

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

export interface UseJob<M = unknown> {
  job: JobState<M> | null;
  running: boolean;
  /** `begin(jobId)` must kick off the backend command. */
  start: (title: string, begin: (jobId: string) => Promise<unknown>, meta?: M) => Promise<void>;
  dismiss: () => void;
}

export interface JobPanelProps {
  job: JobState | null;
  onDismiss: () => void;
}

/** Streams a long-running remote job (job-output / job-done events) into component state. */
export function useJob<M = unknown>(onDone?: (ok: boolean) => void): UseJob<M> {
  const [job, setJob] = useState<JobState<M> | null>(null);
  const idRef = useRef<string | null>(null);
  const doneRef = useRef(onDone);
  doneRef.current = onDone;

  useEffect(() => {
    const subs = [
      listen<JobOutputPayload>("job-output", (e) => {
        if (e.payload.job === idRef.current) setJob((j) => j && { ...j, text: j.text + e.payload.data });
      }),
      listen<JobDonePayload>("job-done", (e) => {
        const p = e.payload;
        if (p.job !== idRef.current) return;
        setJob((j) => j && { ...j, done: true, code: p.code, text: j.text + (p.error ? `\n${p.error}\n` : "") });
        doneRef.current?.(p.code === 0);
      }),
    ];
    return () => subs.forEach((s) => s.then((un) => un()));
  }, []);

  /** `begin(jobId)` must kick off the backend command. */
  const start: UseJob<M>["start"] = async (title, begin, meta) => {
    const id = uid();
    idRef.current = id;
    setJob({ title, text: "", done: false, meta });
    try {
      await begin(id);
    } catch (e) {
      setJob((j) => ({ title: "", ...j, done: true, code: -1, text: errText(e) }));
      doneRef.current?.(false);
    }
  };

  return { job, running: !!job && !job.done, start, dismiss: () => setJob(null) };
}

export function JobPanel({ job, onDismiss }: JobPanelProps) {
  const ref = useRef<HTMLPreElement>(null);
  useEffect(() => {
    if (ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  }, [job?.text]);
  if (!job) return null;
  return (
    <div className="job">
      <div className="job-head">
        {!job.done && <i className="spin" />}
        <b>{job.title}</b>
        <span className={`pill ${!job.done ? "" : job.code === 0 ? "ok" : "bad"}`}>
          {!job.done ? "working…" : job.code === 0 ? "done" : `failed (${job.code})`}
        </span>
        <span className="grow" />
        {job.done && (
          <button className="btn sm ghost" onClick={onDismiss}>
            Dismiss
          </button>
        )}
      </div>
      <pre className="log term-log" ref={ref}>
        {job.text}
      </pre>
    </div>
  );
}
