import { useEffect, useRef, useState } from "react";
import { api, errText, open } from "../api.ts";
import type { LocalEntry, LocalListing } from "../types/files.ts";
import type { Listing } from "../types/core.ts";
import Modal from "../components/Modal.tsx";
import { FsIcon } from "../components/Icons.tsx";
import { joinLocal, joinRemote, parentRemote, trashName } from "./fileManager.ts";

type Entry = Pick<LocalEntry, "name" | "is_dir" | "size"> & { transferable?: boolean; is_link?: boolean };
interface TrashEntry { from: string; name: string }

export function FileSecondPane({ id, sudo, local, initial, revision, onDestination, onUpload, onRemoteTransfer }: {
  id: string; sudo: boolean; local: boolean; initial: string; revision: number;
  onDestination: (path: string) => void;
  onUpload: (path: string, directory: boolean, size: number) => void;
  onRemoteTransfer: (folder: string, entry: Entry, move: boolean) => void;
}) {
  const [listing, setListing] = useState<LocalListing | Listing>();
  const [address, setAddress] = useState(initial);
  const [selected, setSelected] = useState<Entry>();
  const [status, setStatus] = useState("");
  const path = useRef(initial);
  const seq = useRef(0);
  const load = async (target: string) => {
    const token = ++seq.current;
    setStatus("Loading…");
    try {
      const result = local ? await api.localFiles(target) : await api.listDir(id, target, sudo);
      if (token !== seq.current) return;
      path.current = result.path;
      setListing(result);
      onDestination(result.path);
      setAddress(result.path);
      setSelected(undefined);
      setStatus("");
    } catch (error) {
      if (token === seq.current) setStatus(errText(error));
    }
  };
  useEffect(() => {
    if (path.current) void load(path.current);
    return () => { seq.current++; };
  // onDestination is the parent state setter.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [revision, sudo]);
  const choose = async () => {
    const value = await open({ directory: true, title: "Open local folder" });
    if (typeof value === "string") void load(value);
  };
  const child = (name: string) => (local ? joinLocal : joinRemote)(path.current, name);
  const parent = listing && ("parent" in listing ? listing.parent : listing.path === "/" ? null : parentRemote(listing.path));
  const rows: Entry[] = listing?.entries.filter((row) => local || (row.name !== trashName && !row.name.startsWith(".edgepane-stage."))) ?? [];
  return (
    <section className="f-pane" aria-label={local ? "Local files" : "Second remote folder"}>
      <header className="f-pane-head">
        <b>{local ? "Local files" : "Remote folder"}</b>
        <span className="grow" />
        {local && <button className="btn sm" onClick={() => void choose()}>Browse…</button>}
        {local && selected && selected.transferable && <button className="btn sm" onClick={() => onUpload(child(selected.name), selected.is_dir, selected.size)}>Upload ↑</button>}
        {!local && selected && <>
          <button className="btn sm" title="Copy selection to the first pane" onClick={() => onRemoteTransfer(path.current, selected, false)}>← Copy</button>
          <button className="btn sm" title="Move selection to the first pane" onClick={() => onRemoteTransfer(path.current, selected, true)}>← Move</button>
        </>}
      </header>
      {listing && <form className="f-pane-head" onSubmit={(event) => { event.preventDefault(); void load(address); }}>
        <button type="button" className="btn sm" disabled={!parent} aria-label="Parent folder" onClick={() => parent && void load(parent)}>↑</button>
        <input className="f-input grow" value={address} aria-label={local ? "Local folder path" : "Second remote folder path"} onChange={(event) => setAddress(event.target.value)} />
      </form>}
      {status && <p className="f-pane-note" role="status">{status}</p>}
      {!listing && !status && <p className="f-pane-note muted">Choose a local folder to browse or transfer files.</p>}
      {listing && !rows.length && !status && <p className="f-pane-note muted">This folder is empty.</p>}
      <div className="f-pane-rows">
        {rows.map((entry) => (
          <button key={entry.name} className={`f-place ${selected?.name === entry.name ? "on" : ""}`}
            onClick={() => setSelected(entry)} onDoubleClick={() => entry.is_dir && void load(child(entry.name))}
            onKeyDown={(event) => { if (event.key === "Enter" && entry.is_dir) { event.preventDefault(); void load(child(entry.name)); } }}>
            <FsIcon kind={entry.is_link ? "link" : entry.is_dir ? "folder" : "file"} size={16} />
            <span>{entry.name}</span>
          </button>
        ))}
      </div>
    </section>
  );
}

export function FileTrash({ id, folder, sudo, close, restore, discard }: {
  id: string; folder: string; sudo: boolean; close: () => void;
  restore: (entry: TrashEntry) => Promise<boolean>;
  discard: (entry: TrashEntry) => Promise<boolean>;
}) {
  const [entries, setEntries] = useState<TrashEntry[]>([]);
  const [status, setStatus] = useState("Loading trash…");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState("");
  useEffect(() => {
    let active = true;
    const read = async () => {
      try {
        const listing = await api.listDir(id, folder, sudo);
        if (!listing.entries.some((entry) => entry.name === trashName && entry.is_dir && !entry.is_link)) {
          if (active) setStatus("");
          return;
        }
        const trash = joinRemote(listing.path, trashName);
        const slots = await api.listDir(id, trash, sudo);
        const output: TrashEntry[] = [];
        for (const slot of slots.entries.filter((entry) => entry.is_dir && !entry.is_link && entry.name.startsWith("item."))) {
          const group = await api.listDir(id, joinRemote(trash, slot.name), sudo);
          output.push(...group.entries.map((entry) => ({ name: entry.name, from: joinRemote(group.path, entry.name) })));
        }
        if (active) { setEntries(output); setStatus(""); }
      } catch (error) {
        if (active) setStatus(errText(error));
      }
    };
    void read();
    return () => { active = false; };
  }, [folder, id, sudo]);
  const apply = async (entry: TrashEntry, act: (entry: TrashEntry) => Promise<boolean>) => {
    setBusy(true);
    try {
      if (await act(entry)) setEntries((all) => all.filter((item) => item.from !== entry.from));
      setConfirm("");
    } finally { setBusy(false); }
  };
  return (
    <Modal title="Trash in this folder" onClose={close}>
      {status ? <p role="status">{status}</p> : entries.length === 0 ? <p className="muted">Trash is empty.</p> : entries.map((entry) => (
        <div key={entry.from} className="f-transfer">
          <span className="grow">{entry.name}</span>
          <button className="btn sm" disabled={busy} onClick={() => void apply(entry, restore)}>Restore</button>
          <button className="btn sm" disabled={busy} onClick={() => confirm === entry.from ? void apply(entry, discard) : setConfirm(entry.from)}>
            {confirm === entry.from ? "Confirm permanent delete" : "Delete permanently…"}
          </button>
        </div>
      ))}
    </Modal>
  );
}
