import { useEffect, useRef, useState } from "react";
import { getDocument, GlobalWorkerOptions } from "pdfjs-dist";
import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";
import worker from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { errText } from "../api.ts";

GlobalWorkerOptions.workerSrc = worker;

export default function FilePdfPreview({ data }: { data: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [document, setDocument] = useState<PDFDocumentProxy>();
  const [page, setPage] = useState(1);
  const [error, setError] = useState("");
  const [rendering, setRendering] = useState(true);

  useEffect(() => {
    let active = true;
    const task = getDocument({ data: Uint8Array.from(atob(data), (char) => char.charCodeAt(0)), useWasm: false, enableXfa: false });
    void task.promise.then((pdf) => { if (active) setDocument(pdf); }).catch((reason) => { if (active) setError(errText(reason)); });
    return () => { active = false; void task.destroy().catch(() => {}); };
  }, [data]);

  useEffect(() => {
    if (!document) return;
    let active = true;
    let task: RenderTask | undefined;
    setRendering(true);
    setError("");
    void document.getPage(page).then(async (item) => {
      const element = canvas.current;
      if (!active || !element) return;
      const natural = item.getViewport({ scale: 1 });
      const viewport = item.getViewport({ scale: Math.min(2, 1600 / Math.max(natural.width, natural.height)) });
      element.width = Math.ceil(viewport.width);
      element.height = Math.ceil(viewport.height);
      task = item.render({ canvas: element, viewport });
      await task.promise;
      if (active) setRendering(false);
    }).catch((reason) => { if (active) setError(errText(reason)); });
    return () => { active = false; task?.cancel(); };
  }, [document, page]);

  return (
    <div className="f-pdf">
      {document && <div className="f-pane-head">
        <button className="btn sm" disabled={rendering || page <= 1} onClick={() => setPage(page - 1)}>Previous</button>
        <span>Page {page} of {document.numPages}</span>
        <button className="btn sm" disabled={rendering || page >= document.numPages} onClick={() => setPage(page + 1)}>Next</button>
      </div>}
      {error ? <p className="error-box">{error}</p> : rendering && <p className="muted" role="status">Rendering PDF…</p>}
      <canvas ref={canvas} hidden={rendering || !!error} aria-label={`PDF page ${page}`} />
    </div>
  );
}
