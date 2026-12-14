import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import { UiIcon } from "./Icons.tsx";
import Modal from "./Modal.tsx";

interface Props {
  /** the server to look at */
  id: string;
  /** read folders as an administrator when the account may not see them */
  sudo: boolean;
  /** where to start; the nearest folder that exists is used when this one does not */
  start: string;
  title?: string;
  onClose: () => void;
  onPick: (path: string) => void;
}

const parentOf = (p: string) => p.replace(/\/+$/, "").replace(/\/[^/]*$/, "") || "/";
const join = (dir: string, name: string) => `${dir === "/" ? "" : dir.replace(/\/+$/, "")}/${name}`;

/** Choose a folder on the server by walking through them, or type its path. */
export default function FolderPicker({ id, sudo, start, title = "Choose a folder", onClose, onPick }: Props) {
  const [path, setPath] = useState(start.startsWith("/") ? start : "/");
  const [typed, setTyped] = useState(path);
  const [dirs, setDirs] = useState<string[] | null>(null);
  const [note, setNote] = useState("");

  /** Open a folder; one that is missing falls back to the nearest one above it that exists. */
  const open = useCallback(
    async (want: string) => {
      setDirs(null);
      let p = want || "/";
      for (let i = 0; i < 12; i++) {
        try {
          const l = await api.listDir(id, p, sudo);
          setPath(l.path || p);
          setTyped(l.path || p);
          setDirs(l.entries.filter((e) => e.is_dir).map((e) => e.name).sort((a, b) => a.localeCompare(b)));
          setNote(p !== want ? `${want} does not exist yet. It is made when you get the code. Showing ${p}.` : "");
          return;
        } catch (e) {
          if (p === "/") {
            setPath("/");
            setDirs([]);
            setNote(errText(e));
            return;
          }
          p = parentOf(p);
        }
      }
    },
    [id, sudo],
  );

  useEffect(() => {
    void open(path);
    // only the first look comes from the starting folder
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" onClick={() => onPick(path)}>
            Choose this folder
          </button>
        </>
      }
    >
      <form
        className="fp-bar"
        onSubmit={(e) => {
          e.preventDefault();
          void open(typed.trim());
        }}
      >
        <button type="button" className="btn sm" disabled={path === "/"} onClick={() => void open(parentOf(path))} title="Up one folder" aria-label="Up one folder">
          <UiIcon name="chevronUp" size={13} />
        </button>
        <input className="mono" value={typed} spellCheck={false} aria-label="Folder path" onChange={(e) => setTyped(e.target.value)} />
        <button type="submit" className="btn sm">
          Go
        </button>
      </form>
      <ul className="fp-list" aria-label={`Folders in ${path}`}>
        {dirs === null && <li className="hint fp-empty">Looking…</li>}
        {dirs?.length === 0 && <li className="hint fp-empty">No folders in here.</li>}
        {dirs?.map((d) => (
          <li key={d}>
            <button type="button" className="fp-dir" onClick={() => void open(join(path, d))}>
              <UiIcon name="folder" size={15} /> {d}
            </button>
          </li>
        ))}
      </ul>
      {note && <p className="small muted">{note}</p>}
    </Modal>
  );
}
