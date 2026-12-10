import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../../api.ts";
import LogsModal from "../../components/LogsModal.tsx";
import Modal from "../../components/Modal.tsx";
import { useToast } from "../../components/Toast.tsx";
import type { CleanupItem, DockerInspect } from "../../types/ops.ts";

export function LogsDialog({ id, name, service, onClose }: { id: string; name: string; service?: boolean; onClose: () => void }) {
  return <LogsModal title={`Logs · ${name}`} load={(tail) => (service ? api.dockerServiceLogs(id, name, tail) : api.dockerLogs(id, name, tail))} deps={[id, name, service]} onClose={onClose} />;
}

export function DetailsDialog({ id, name, onClose }: { id: string; name: string; onClose: () => void }) {
  const [d, setD] = useState<DockerInspect | null>(null);
  const [err, setErr] = useState("");
  useEffect(() => {
    api.dockerInspect(id, name).then(setD).catch((e) => setErr(errText(e)));
  }, [id, name]);

  const row = (k: string, v: ReactNode) => (
    <div className="dk-kv">
      <span>{k}</span>
      <div>{v}</div>
    </div>
  );
  return (
    <Modal title={`Details · ${name}`} onClose={onClose} wide footer={<button className="btn" onClick={onClose}>Close</button>}>
      {err && <div className="error-box">{err}</div>}
      {!d && !err && <p className="hint">Reading details…</p>}
      {d && (
        <div className="dk-details">
          {row("Image", <span className="mono">{d.image}</span>)}
          {row("Command", <span className="mono">{d.command || "(image default)"}</span>)}
          {row("Created", d.created)}
          {row("Started", d.started)}
          {row("Restart policy", `${d.restartPolicy || "no"}${d.restartCount ? ` · restarted ${d.restartCount} times` : ""}`)}
          {row("Ports", d.ports.length ? d.ports.map((p) => <div key={p} className="mono">{p}</div>) : "none")}
          {row("Networks", d.networks.join(", ") || "none")}
          {row("Mounts", d.mounts.length ? d.mounts.map((m) => <div key={m.dest} className="mono">{m.source} → {m.dest} <span className="muted">({m.kind}{m.rw ? "" : ", read-only"})</span></div>) : "none")}
          {row("Environment", d.env.length ? d.env.map((e) => <div key={e} className="mono">{e}</div>) : "none")}
          <p className="muted small">Values of variables that look like passwords, keys or tokens are hidden.</p>
        </div>
      )}
    </Modal>
  );
}

const KIND_TEXT = {
  containers: { title: "Remove stopped containers", warn: "These containers are deleted. Their images and named volumes stay." },
  images: { title: "Remove unused images", warn: "These untagged images are deleted from the server. Anything you need can be pulled again." },
  volumes: { title: "Remove unused volumes", warn: "No container uses these volumes. Removing one deletes its data for good and cannot be undone." },
} as const;

/** Shows exactly what a cleanup will remove, and removes only what is still unused when you confirm. */
export function CleanupDialog({ id, kind, onClose, onDone }: { id: string; kind: "containers" | "images" | "volumes"; onClose: () => void; onDone: () => void }) {
  const toast = useToast();
  const [items, setItems] = useState<CleanupItem[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api
      .dockerCleanupPreview(id, kind)
      .then((l) => {
        setItems(l);
        // volumes hold data: nothing is ticked until you choose
        setPicked(kind === "volumes" ? new Set() : new Set(l.map((i) => i.name)));
      })
      .catch((e) => (toast(errText(e), "error"), setItems([])));
  }, [id, kind, toast]);

  const go = async () => {
    setBusy(true);
    try {
      const n = await api.dockerCleanup(id, kind, [...picked]);
      toast(n ? `Removed ${n}.` : "Nothing was removed: those items are in use now.");
      onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "error");
      setBusy(false);
    }
  };

  const t = KIND_TEXT[kind];
  return (
    <Modal
      title={t.title}
      onClose={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn danger" disabled={busy || picked.size === 0} onClick={go}>
            {busy ? "Removing…" : `Remove ${picked.size}`}
          </button>
        </>
      }
    >
      {items === null ? (
        <p className="hint">Looking for what can go…</p>
      ) : items.length === 0 ? (
        <p>Nothing to remove.</p>
      ) : (
        <>
          <p>{t.warn}</p>
          <ul className="dk-clean">
            {items.map((i) => (
              <li key={i.name}>
                <label>
                  <input type="checkbox" checked={picked.has(i.name)} onChange={(e) => setPicked((s) => (e.target.checked ? new Set(s).add(i.name) : new Set([...s].filter((x) => x !== i.name))))} />
                  <span className="mono">{i.name}</span>
                  <span className="muted small">{i.detail}</span>
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
    </Modal>
  );
}

/** Build an image from a Dockerfile in a folder on the server. */
export function BuildDialog({ onClose, onBuild }: { onClose: () => void; onBuild: (context: string, tag: string, dockerfile: string) => void }) {
  const [ctx, setCtx] = useState("");
  const [tag, setTag] = useState("");
  const [df, setDf] = useState("");
  return (
    <Modal
      title="Build an image"
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ctx.trim()} onClick={() => onBuild(ctx.trim(), tag.trim(), df.trim())}>
            Build
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>Folder on the server (the build context)</span>
          <input value={ctx} spellCheck={false} placeholder="/srv/app" autoFocus onChange={(e) => setCtx(e.target.value)} />
        </label>
        <label className="field">
          <span>Image name (optional)</span>
          <input value={tag} spellCheck={false} placeholder="myapp:1.0" onChange={(e) => setTag(e.target.value)} />
        </label>
        <label className="field">
          <span>Dockerfile (optional)</span>
          <input value={df} spellCheck={false} placeholder="Dockerfile" onChange={(e) => setDf(e.target.value)} />
        </label>
      </div>
      <p className="muted small">The build runs on the server with the files in that folder. Its output shows while it works.</p>
    </Modal>
  );
}

/** The registries this server is logged in to, and a login form. The password is sent once and not kept. */
export function RegistriesDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const toast = useToast();
  const [list, setList] = useState<string[] | null>(null);
  const [registry, setRegistry] = useState("");
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const load = useCallback(() => api.dockerRegistries(id).then(setList).catch(() => setList([])), [id]);
  useEffect(() => void load(), [load]);

  const login = async () => {
    setBusy(true);
    setError("");
    try {
      toast(await api.dockerLogin(id, registry, user, pass));
      setPass("");
      await load();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const logout = async (r: string) => {
    try {
      await api.dockerLogout(id, r);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  return (
    <Modal title="Registries" onClose={onClose} form footer={<button className="btn" onClick={onClose}>Close</button>}>
      <h4 className="dk-h">Logged in</h4>
      {list === null ? (
        <p className="hint">Reading…</p>
      ) : list.length === 0 ? (
        <p className="muted">Not logged in to any registry. Public images do not need it.</p>
      ) : (
        <ul className="dk-clean">
          {list.map((r) => (
            <li key={r} className="dk-reg">
              <span className="mono">{r}</span>
              <button className="btn sm ghost" onClick={() => logout(r)}>
                Log out
              </button>
            </li>
          ))}
        </ul>
      )}
      <h4 className="dk-h">Log in</h4>
      <div className="form-grid">
        <label className="field span2">
          <span>Registry (empty for Docker Hub)</span>
          <input value={registry} spellCheck={false} placeholder="ghcr.io" onChange={(e) => setRegistry(e.target.value)} />
        </label>
        <label className="field">
          <span>User name</span>
          <input value={user} autoComplete="off" onChange={(e) => setUser(e.target.value)} />
        </label>
        <label className="field">
          <span>Password or access token</span>
          <input type="password" value={pass} autoComplete="new-password" onChange={(e) => setPass(e.target.value)} />
        </label>
      </div>
      {error && <div className="error-box">{error}</div>}
      <div className="dk-login">
        <button className="btn primary" disabled={busy || !user.trim() || !pass} onClick={login}>
          {busy ? "Logging in…" : "Log in"}
        </button>
      </div>
      <p className="muted small">The password goes straight to the server and is not stored by EdgePane. The server keeps the login in its Docker config, so use an access token with the fewest rights needed.</p>
    </Modal>
  );
}
