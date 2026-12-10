import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText, listen } from "../api.ts";
import { bytes } from "../lib/format.ts";
import type { FileTransfer } from "../types/files.ts";
import { joinLocal, joinRemote, localName, remoteName, trashName } from "./fileManager.ts";

type TransferInput = Omit<FileTransfer, "job" | "replace"> & { sudo: boolean };
type TransferState = "Queued" | "Running" | "Done" | "Failed" | "Canceled";
interface TransferItem extends TransferInput {
  job: string;
  state: TransferState;
  bytes: number;
  total: number;
  error?: string;
}

export type ResolveDestination = (
  path: string, directory: boolean, action: (path: string, replace: boolean) => Promise<void>, local?: boolean, allowReplace?: boolean,
) => Promise<string | null>;

export function useFileTransfers(id: string, destination: ResolveDestination, refresh: () => void) {
  const [items, setItems] = useState<TransferItem[]>([]);
  const [shown, setShown] = useState(false);
  const started = useRef<string | null>(null);
  const canceled = useRef(new Set<string>());
  const changed = useRef(false);
  const update = useCallback((job: string, change: Partial<TransferItem>) => {
    setItems((all) => all.map((item) => item.job === job ? { ...item, ...change } : item));
  }, []);

  const add = useCallback((input: TransferInput[], failures: { input: TransferInput; error: string }[] = []) => {
    setItems((all) => [
      ...all,
      ...input.map((item): TransferItem => ({ ...item, job: crypto.randomUUID(), bytes: 0, total: item.size, state: "Queued" })),
      ...failures.map(({ input, error }): TransferItem => ({ ...input, job: crypto.randomUUID(), bytes: 0, total: input.size, state: "Failed", error })),
    ]);
    setShown(true);
  }, []);

  useEffect(() => {
    const off = listen<{ job: string; bytes: number; total: number }>("file-transfer-progress", ({ payload }) => {
      update(payload.job, { bytes: payload.bytes, total: payload.total });
    });
    return () => { void off.then((unsubscribe) => unsubscribe()).catch(() => {}); };
  }, [update]);

  const next = items.find((item) => item.state === "Queued");
  useEffect(() => {
    if (started.current || !next) return;
    started.current = next.job;
    update(next.job, { state: "Running" });
    const isCanceled = () => canceled.current.has(next.job);
    const transfer = async () => {
      const entries = !next.directory ? [] : next.upload
        ? (await api.localFiles(next.local)).entries
        : (await api.listDir(id, next.remote, next.sudo)).entries
          .filter((entry) => entry.name !== trashName && !entry.name.startsWith(".edgepane-stage."))
          .map((entry) => ({ ...entry, transferable: !entry.is_link }));
      if (isCanceled()) return false;
      const target = await destination(next.upload ? next.remote : next.local, next.directory, async (path, replace) => {
        if (isCanceled()) throw new Error("Transfer canceled");
        const { job, local, remote, upload, directory, size, sudo } = next;
        await api.fileTransfer(id, { job, local: upload ? local : path, remote: upload ? path : remote, upload, directory, size, replace }, sudo);
      }, !next.upload);
      if (!target || isCanceled()) return false;

      const children: TransferInput[] = [];
      const failures: { input: TransferInput; error: string }[] = [];
      for (const entry of entries) {
        const input = {
          local: next.upload ? next.local : target,
          remote: joinRemote(next.upload ? target : next.remote, entry.name),
          upload: next.upload, directory: entry.is_dir, sudo: next.sudo, size: entry.size,
        };
        try {
          input.local = joinLocal(input.local, entry.name);
          if (!entry.transferable) throw new Error("Folder transfers skip symbolic links and special files");
          children.push(input);
        } catch (error) { failures.push({ input, error: errText(error) }); }
      }
      if (children.length || failures.length) add(children, failures);
      return true;
    };

    void transfer().then((done) => {
      changed.current ||= done;
      update(next.job, { state: done ? "Done" : "Canceled" });
    }).catch((error) => {
      update(next.job, isCanceled() ? { state: "Canceled" } : { state: "Failed", error: errText(error) });
    }).finally(() => {
      canceled.current.delete(next.job);
      started.current = null;
      // Flush the lock change even when React rendered the completed item before finally ran.
      setItems((all) => [...all]);
    });
  }, [add, destination, id, next, update]);

  const cancel = (item: TransferItem) => {
    if (item.state === "Queued") update(item.job, { state: "Canceled" });
    if (item.state === "Running") {
      canceled.current.add(item.job);
      void api.cancelFileTransfer(item.job);
    }
  };
  const retry = (item: TransferItem) => {
    if (item.error?.includes("symbolic links") || item.error?.includes("local filename")) return;
    update(item.job, { state: "Queued", error: undefined, bytes: 0 });
  };
  const busy = items.some((item) => item.state === "Running" || item.state === "Queued");
  const outstanding = items.filter((item) => item.state === "Queued" || item.state === "Running").length;
  useEffect(() => {
    if (!busy && changed.current) {
      changed.current = false;
      refresh();
    }
  }, [busy, refresh]);
  const view = shown && (
    <section className="f-transfers" aria-label="Transfer queue">
      <header><b>Transfers</b><span className="grow" />
        {busy && <button className="btn sm" onClick={() => items.forEach(cancel)}>Cancel all</button>}
        {items.some((item) => item.state === "Done" || item.state === "Canceled") &&
          <button className="btn sm" onClick={() => setItems((all) => all.filter((item) => ["Queued", "Running", "Failed"].includes(item.state)))}>Clear finished</button>}
        <button className="btn sm" onClick={() => setShown(false)}>Hide</button>
      </header>
      {items.length === 0 && <p className="f-pane-note muted">No transfers yet.</p>}
      {items.map((item) => (
        <div className="f-transfer" key={item.job}>
          <span className="grow" title={item.remote}>
            {item.upload ? "↑" : "↓"} {item.upload ? localName(item.local) : remoteName(item.remote)}
            <small className="muted"> · {item.state}{item.error && ` · ${item.error}`}</small>
          </span>
          {item.state === "Running" && !item.directory && (
            <><progress aria-label="Transfer progress" max={Math.max(item.total, item.bytes)} value={item.total ? item.bytes : undefined} />
              <small>{bytes(item.bytes)}{item.total ? ` / ${bytes(item.total)}` : ""}</small></>
          )}
          {(item.state === "Running" || item.state === "Queued") && <button className="btn sm" onClick={() => cancel(item)}>Cancel</button>}
          {(item.state === "Failed" || item.state === "Canceled") && !/symbolic links|local filename/.test(item.error ?? "") && <button className="btn sm" onClick={() => retry(item)}>Retry</button>}
        </div>
      ))}
    </section>
  );
  return { add, show: () => setShown((value) => !value), view, busy, outstanding };
}
