import { useEffect, useRef, useState } from "react";
import { errText, listen, uid } from "../api.js";

/** Streams a long-running remote job (job-output / job-done events) into component state. */
export function useJob(onDone) {
  const [job, setJob] = useState(null); // {title, text, done, code, meta}
  const idRef = useRef(null);
  const doneRef = useRef(onDone);
  doneRef.current = onDone;

  useEffect(() => {
    const subs = [
      listen("job-output", (e) => {
        if (e.payload.job === idRef.current) setJob((j) => j && { ...j, text: j.text + e.payload.data });
      }),
      listen("job-done", (e) => {
        const p = e.payload;
        if (p.job !== idRef.current) return;
        setJob((j) => j && { ...j, done: true, code: p.code, text: j.text + (p.error ? `\n${p.error}\n` : "") });
        doneRef.current?.(p.code === 0);
      }),
    ];
    return () => subs.forEach((s) => s.then((un) => un()));
  }, []);

  /** `begin(jobId)` must kick off the backend command. */
  const start = async (title, begin, meta) => {
    const id = uid();
    idRef.current = id;
    setJob({ title, text: "", done: false, meta });
    try {
      await begin(id);
    } catch (e) {
      setJob((j) => ({ ...j, done: true, code: -1, text: errText(e) }));
      doneRef.current?.(false);
    }
  };

  return { job, running: !!job && !job.done, start, dismiss: () => setJob(null) };
}

export function JobPanel({ job, onDismiss }) {
  const ref = useRef(null);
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
