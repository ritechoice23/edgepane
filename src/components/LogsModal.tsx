import { useEffect, useRef, useState } from "react";
import type { DependencyList, ReactNode } from "react";
import { errText } from "../api.ts";
import Modal from "./Modal.tsx";

const TAILS = [100, 300, 1000, 2000];

interface LogsModalProps {
  title: string;
  /** Fetches the last `tail` lines. */
  load: (tail: number) => Promise<string>;
  /** Everything `load` depends on; the log is fetched again when one of these changes. */
  deps: DependencyList;
  /** Stops live updating (and disables its checkbox), for logs that no longer change. */
  paused?: boolean;
  /** Controls shown before the "Keep updating" checkbox. */
  leading?: ReactNode;
  /** Controls shown after the "Keep updating" checkbox. */
  trailing?: ReactNode;
  onClose: () => void;
}

/** A log viewer that fetches the tail of a log and, while "Keep updating" is on, refreshes it every few seconds. */
export default function LogsModal({ title, load, deps, paused, leading, trailing, onClose }: LogsModalProps) {
  const [text, setText] = useState("Loading…");
  const [tail, setTail] = useState(300);
  const [follow, setFollow] = useState(true);
  const box = useRef<HTMLPreElement>(null);
  const live = follow && !paused;

  useEffect(() => {
    let stop = false;
    const refresh = () =>
      load(tail)
        .then((t) => {
          if (stop) return;
          setText(t.trim() || "(no output yet)");
          requestAnimationFrame(() => box.current && (box.current.scrollTop = box.current.scrollHeight));
        })
        .catch((e) => !stop && setText(errText(e)));
    void refresh();
    const timer = live ? setInterval(refresh, 3000) : undefined;
    return () => {
      stop = true;
      if (timer) clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `load` is rebuilt every render; `deps` says when it changes
  }, [tail, live, ...deps]);

  return (
    <Modal
      title={title}
      onClose={onClose}
      wide
      footer={
        <>
          {leading}
          <label className="dk-opt">
            <input type="checkbox" checked={follow} disabled={paused} onChange={(e) => setFollow(e.target.checked)} /> Keep updating
          </label>
          {trailing}
          <select className="dk-tail" value={tail} onChange={(e) => setTail(Number(e.target.value))}>
            {TAILS.map((n) => (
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
