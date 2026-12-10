import { lazy, Suspense, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { dateTime } from "../lib/format.ts";
import type { Snap } from "../types/core.ts";
import { DiffView, liveText } from "./activity/shared.tsx";
import { previewType, remoteName } from "./fileManager.ts";

const PdfPreview = lazy(() => import("./FilePdfPreview.tsx"));

export function FileDetails({ id, path, sudo, mode, close, download }: {
  id: string; path: string; sudo: boolean; mode: "preview" | "link"; close: () => void; download: () => void;
}) {
  const [value, setValue] = useState<string>();
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void api.fileInspect(id, path, mode === "preview", sudo).then((data) => {
      if (active) setValue(data);
    }).catch((reason) => { if (active) setError(errText(reason)); });
    return () => { active = false; };
  }, [id, mode, path, sudo]);
  const name = remoteName(path);
  const mime = previewType(name);
  const url = value === undefined ? "" : `data:${mime};base64,${value}`;
  return (
    <Modal title={name} onClose={close} wide footer={
      <>{mode === "preview" && <button className="btn" onClick={download}>Download…</button>}
      <button className="btn" onClick={close}>Close</button></>
    }>
      {error ? <div className="error-box">{error}</div> : value === undefined ? <p className="muted">Loading…</p>
        : mode === "link" ? <pre className="f-link-target">{value.replace(/\n$/, "")}</pre>
          : mime === "application/pdf" ? <Suspense fallback={<p className="muted">Loading PDF preview…</p>}><PdfPreview data={value} /></Suspense>
            : <img className="f-preview-image" src={url} alt={name} />}
    </Modal>
  );
}

export function FileVersions({ id, server, path, sudo, close, restored }: {
  id: string; server: string; path: string; sudo: boolean; close: () => void; restored: () => void;
}) {
  const [versions, setVersions] = useState<Snap[]>();
  const [selected, setSelected] = useState<Snap>();
  const [compare, setCompare] = useState<{ then: string; now: string }>();
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [reload, setReload] = useState(0);
  useEffect(() => {
    let active = true;
    api.snapList(server, path).then((list) => { if (active) setVersions(list); })
      .catch((reason) => { if (active) setError(errText(reason)); });
    return () => { active = false; };
  }, [path, reload, server]);
  useEffect(() => {
    if (!selected) return;
    let active = true;
    Promise.all([api.snapRead(server, selected.id), liveText(id, selected, sudo)])
      .then(([then, now]) => { if (active) setCompare({ then, now }); })
      .catch((reason) => { if (active) setError(errText(reason)); });
    return () => { active = false; };
  }, [id, reload, selected, server, sudo]);
  const restore = async () => {
    if (!selected || restoring) return;
    setRestoring(true);
    setError("");
    try {
      await api.snapRestore(id, selected.id);
      setCompare(undefined);
      setConfirm(false);
      setReload((value) => value + 1);
      restored();
    } catch (reason) { setError(errText(reason)); }
    finally { setRestoring(false); }
  };
  return (
    <Modal title={`Version history · ${remoteName(path)}`} onClose={close} wide footer={
      <>{confirm && <span>Replace the current file?</span>}
      <button className={`btn ${confirm ? "danger-fill" : ""}`} disabled={!compare || restoring} onClick={() => confirm ? void restore() : setConfirm(true)}>
        {confirm ? "Restore version" : "Restore…"}
      </button>
      <button className="btn" onClick={close}>Close</button></>
    }>
      {error && <div className="error-box">{error}</div>}
      {!versions ? !error && <p className="muted">Loading…</p> : versions.length === 0
        ? <p className="muted">There are no saved versions for this file.</p>
        : <label>Saved version <select value={selected?.id ?? ""} onChange={(event) => {
          setSelected(versions.find((item) => item.id === event.target.value));
          setCompare(undefined);
          setConfirm(false);
          setError("");
        }}>
          <option value="">Choose a version</option>
          {versions.map((item) => <option key={item.id} value={item.id}>{dateTime(item.ts)} · {item.reason}</option>)}
        </select></label>}
      {selected && (compare ? <DiffView a={compare.then} b={compare.now} /> : !error && <p className="muted">Comparing…</p>)}
    </Modal>
  );
}
