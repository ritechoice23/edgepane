import { machine, walls } from "../lib/machine.ts";
import Modal from "../components/Modal.tsx";
import { useCallback, useEffect, useState } from "react";
import type { ConnectedReq, ConnectingState } from "../App.tsx";
import { api, errText } from "../api.ts";
import { UiIcon } from "../components/Icons.tsx";
import SysButtons from "../components/SysButtons.tsx";
import { useToast } from "../components/Toast.tsx";
import { matchesMachine, visibleSelection } from "../lib/machineSearch.ts";
import { forgetMeta, saveMeta, seedMeta } from "../lib/servermeta.ts";
import { Bell } from "../os/TopBar.tsx";
import type { NotifAction } from "../os/registry.tsx";
import type { Connected, Profile, Session, SystemInfo } from "../types/core.ts";
import { useAlerts } from "../notifications.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useThemePref } from "../theme.ts";
import edgePaneIcon from "../assets/edgepane.svg";
import Login, { MachineLoading } from "./Login.tsx";
import FleetApply from "./FleetApply.tsx";
import type { FleetTarget } from "./FleetApply.tsx";
import ImportServers from "./ImportServers.tsx";

let firstLaunch = true;

const timeAgo = (ms: number) => {
  const m = Math.round((Date.now() - ms) / 60000);
  if (m < 2) return "just now";
  if (m < 60) return `${m} min ago`;
  if (m < 1440) return `${Math.round(m / 60)} h ago`;
  return `${Math.round(m / 1440)} d ago`;
};

/** A server that is open right now: what it is, four numbers, and a way back in. */
/** The server key the backend files tags and history under (mirrors store::server_key). */
const serverKey = (user: string, host: string, port: number) => {
  const clean = (s: string) => s.replace(/[^A-Za-z0-9.-]/g, "_");
  return `${clean(user)}@${clean(host.toLowerCase())}_${port}`;
};

function TagRow({ tags, onTags }: { tags: string[]; onTags: (next: string[]) => void }) {
  const [adding, setAdding] = useState(false);
  const [newTag, setNewTag] = useState("");
  const addTag = () => {
    const v = newTag.trim();
    setAdding(false);
    setNewTag("");
    if (v) onTags([...tags, v]);
  };
  return (
    <div className="srv-tags">
      {tags.map((t) => (
        <span key={t} className="pill srv-tag">
          {t}
          <button aria-label={`Remove tag ${t}`} onClick={() => onTags(tags.filter((x) => x !== t))}>
            ×
          </button>
        </span>
      ))}
      {adding ? (
        <input className="srv-newtag" autoFocus value={newTag} maxLength={24} placeholder="tag" onChange={(e) => setNewTag(e.target.value)} onBlur={addTag} onKeyDown={(e) => (e.key === "Enter" ? addTag() : e.key === "Escape" ? (setAdding(false), setNewTag("")) : undefined)} />
      ) : (
        <button className="pill srv-addtag" title="Add a tag to tell servers apart" onClick={() => setAdding(true)}>
          + tag
        </button>
      )}
    </div>
  );
}

function Activity({ s }: { s: Session }) {
  const alerts = useAlerts(s.id);

  // false once a check failed (the server stopped answering)
  const [info, setInfo] = useState<SystemInfo | false | null>(null);
  useEffect(() => {
    let stop = false;
    const tick = () =>
      api
        .systemInfo(s.id)
        .then((i) => {
          if (stop) return;
          setInfo(i);
          saveMeta(s.profileId, i);
        })
        .catch(() => !stop && setInfo(false));
    tick();
    const t = setInterval(tick, 15000);
    return () => {
      stop = true;
      clearInterval(t);
    };
  }, [s.id, s.profileId]);

  if (info === false || alerts.some(a => a.kind === "offline")) return <span>Not responding</span>;
  return <span className="machine-live">Open now{alerts.length ? " · " + alerts.length + " alerts" : ""}</span>;
}

export interface HomeProps {
  sessions: Session[];
  recentSessionId: string | null;
  connecting: ConnectingState | null;
  onEnter: (id: string) => void;
  onCloseServer: (id: string) => void;
  onForgotten: (profileId: string) => void;
  onConnectProfile: (p: Profile) => Promise<void>;
  onNewServer: () => void;
  onCancelConnect: () => void;
  onConnected: (c: Connected, req: ConnectedReq, profile: Profile) => void;
  onAction: (a: NotifAction) => void;
  onSettings: (section?: string) => void;
}

export default function Home({ sessions, recentSessionId, connecting, onEnter, onCloseServer, onForgotten, onConnectProfile, onNewServer, onCancelConnect, onConnected, onAction, onSettings }: HomeProps) {
  const toast = useToast();
  const keys = useBindings();
  const [, setPref, resolved] = useThemePref();
  const [profiles, setProfiles] = useState<Profile[] | null>(null);
  const [importing, setImporting] = useState(false);
  // servers ticked for an action on several at once, and the tags that tell servers apart
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [tags, setTags] = useState<Record<string, string[]>>({});
  const [filter, setFilter] = useState("");
  const [action, setAction] = useState<"command" | "update" | null>(null);
  useEffect(() => {
    api.fleetTagsGet().then(setTags).catch(() => {});
  }, []);
  const setServerTags = async (key: string, next: string[]) => {
    try {
      const saved = await api.fleetTagsSet(key, next);
      setTags((t) => ({ ...t, [key]: saved }));
    } catch (e) {
      toast(errText(e), "error");
    }
  };
  const tick = (id: string) =>
    setPicked((s) => {
      const n = new Set(s);
      n.has(id) ? n.delete(id) : n.add(id);
      return n;
    });

  const [loadError, setLoadError] = useState("");
  const [single, setSingle] = useState<Profile>();
  useEffect(() => {
    if (!firstLaunch || !profiles) return;
    firstLaunch = false;
    if (!sessions.length && profiles.length === 1 && !connecting) setSingle(profiles[0]);
  }, [profiles, sessions.length, connecting]);
  useEffect(() => { if (connecting) setSingle(undefined); }, [connecting]);
  const refresh = useCallback(
    () =>
      api
        .profilesList()
        .then((l) => { seedMeta(l); setProfiles(l); setLoadError(""); })
        .catch(e => setLoadError(errText(e))),
    []
  );
  useEffect(() => {
    refresh();
  }, [refresh, connecting]);
  // Opening a different data folder brings in that folder's servers.
  useEffect(() => {
    window.addEventListener("edgepane:data-changed", refresh);
    return () => window.removeEventListener("edgepane:data-changed", refresh);
  }, [refresh]);

  const forget = async (p: Profile) => {
    if (!confirm(`Forget ${p.name} (${p.user}@${p.host}:${p.port}) and remove its saved workspace?`)) return;
    try {
      await api.profileDelete(p.id);
      onForgotten(p.id);
      setProfiles((list) => list?.filter((profile) => profile.id !== p.id) ?? null);
      forgetMeta(p.id);
      machine(p.id).remove();
      toast(`Forgot ${p.name}`);
      refresh();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const [manage, setManage] = useState(false);
  const [query, search] = useState("");
  const [menu, setMenu] = useState("");
  const [editing, edit] = useState<Profile>();
  const [opening, setOpening] = useState<Profile | null>(null);
  const [adding, add] = useState(false);
  const [tag, setTag] = useState("");
  const [, redraw] = useState(0);
  useEffect(() => {
    const update = () => redraw(n => n + 1);
    window.addEventListener("edgepane:machine", update);
    const timer = setInterval(update, 60000);
    return () => { clearInterval(timer); window.removeEventListener("edgepane:machine", update); };
  }, []);
  const changeMode = () => { setManage(!manage); setPicked(new Set()); setFilter(""); };
  const matches = (name: string, host: string, user: string, key: string) =>
    matchesMachine(query, name, host, user, tags[key] || []);
  const openIds = new Set(sessions.map((s) => s.profileId));
  const saved = (profiles || []).filter((p) => !openIds.has(p.id));
  const empty = profiles && sessions.length === 0 && saved.length === 0;
  const allTags = [...new Set([...sessions.flatMap((s) => tags[s.key] || []), ...saved.flatMap((p) => tags[serverKey(p.user, p.host, p.port)] || [])])].sort();
  const visible = (filter ? sessions.filter((s) => (tags[s.key] || []).includes(filter)) : sessions).filter(s => matches(s.label,s.host,s.user,s.key));
  const savedKey = (p: Profile) => serverKey(p.user, p.host, p.port);
  const savedShown = saved.filter((p) => !filter || (tags[savedKey(p)] || []).includes(filter)).filter(p => matches(p.name,p.host,p.user,savedKey(p)));
  const targets: FleetTarget[] = [
    ...visible.filter((s) => picked.has(s.id)).map((s) => ({ id: s.id, label: `${s.label} (${s.user}@${s.host}:${s.port})` })),
    ...savedShown.filter((p) => picked.has("p:" + p.id)).map((p) => ({ profile: p, label: `${p.name} (${p.user}@${p.host}:${p.port})` })),
  ];
  const allIds = [...visible.map((s) => s.id), ...savedShown.map((p) => "p:" + p.id)];

  const rows = [
    ...visible.map(s => ({ id:s.id, pid:s.profileId || s.id, key:s.key, name:s.label, s, p:undefined })),
    ...savedShown.map(p => ({ id:"p:"+p.id, pid:p.id, key:savedKey(p), name:p.name, s:undefined, p })),
  ].map(r => ({ ...r, pref:machine(r.pid) })).sort((a,b) =>
    Number(b.pref.pinned)-Number(a.pref.pinned) || Number(b.id===recentSessionId)-Number(a.id===recentSessionId) || b.pref.last-a.pref.last);
  const selected = rows.find(r => r.id === menu);
  const profile = opening ?? (connecting ? connecting.profile : editing || single);
  const open = async (r: typeof rows[number]) => {
    if (opening) return;
    if (r.s) return onEnter(r.id);
    setOpening(r.p!);
    try { await onConnectProfile(r.p!); } finally { setOpening(null); }
  };
  useEffect(() => {
    if (opening || single || connecting || editing || manage || menu || importing || action) return;
    const key = (e: KeyboardEvent) => {
      if (document.querySelector(".overlay") || e.ctrlKey || e.altKey || e.metaKey) return;
      const input = document.querySelector<HTMLInputElement>(".machine-find");
      const cards = Array.from(document.querySelectorAll<HTMLButtonElement>(".machine-grid .machine-open"));
      if (e.key === "Escape") { search(""); cards[0]?.focus(); return; }
      if (e.target === input) {
        if (e.key === "Enter") cards[0]?.click();
        if (e.key === "ArrowDown") cards[0]?.focus();
        return;
      }
      if (e.key.length === 1 && e.key !== " ") {
        e.preventDefault(); input?.focus();
        if (e.key !== "/") search(q => q + e.key);
      }
      const i = cards.indexOf(document.activeElement as HTMLButtonElement);
      const cols = cards.filter(c => c.getBoundingClientRect().top === cards[0].getBoundingClientRect().top).length;
      const step = new Map([["ArrowRight",1],["ArrowLeft",-1],["ArrowUp",-cols],["ArrowDown",cols]]).get(e.key);
      if (step) { e.preventDefault(); cards[i < 0 ? 0 : i+step]?.focus(); }
    };
    window.addEventListener("keydown",key);
    return () => window.removeEventListener("keydown",key);
  }, [opening,single,connecting,editing,manage,menu,importing,action]);
  return (
    <div className="home machines" data-wall={profile ? walls[machine(profile.id).wall] : "Midnight"}>
      <div className="home-bar" data-tauri-drag-region>
        <div className="home-brand" data-tauri-drag-region>
          <img src={edgePaneIcon} alt="" width="20" height="20" />
          EdgePane
        </div>
        <div className="home-bar-r">
          <Bell onAction={onAction} />
          <button className="menu-btn" title={`Settings (${formatCombo(keys.settings)})`} aria-label="Settings" onClick={() => onSettings()}>
            <UiIcon name="config" size={15} />
          </button>
          <button className="menu-btn" title="Switch light / dark" aria-label="Switch light or dark" onClick={() => setPref(resolved === "dark" ? "light" : "dark")}>
            <UiIcon name={resolved === "dark" ? "sun" : "moon"} size={15} />
          </button>
          {!opening && !connecting && !editing && !single && <>
            <button className="mc-btn" onClick={changeMode}>{manage ? "Done" : "Manage"}</button>
            {!manage && <button className="mc-btn" onClick={onNewServer}>+ Add machine</button>}
          </>}
          <SysButtons />
        </div>
      </div>

      {opening ? (
        <MachineLoading id={opening.id} name={opening.name || opening.host} />
      ) : connecting || editing || single ? (
        <Login startup={!!single && !connecting} key={(connecting ? "connect:" : "") + (profile?.id || "new")} editing={!!editing} initial={profile} initialError={connecting?.error} initialTrust={connecting?.trust} initialTrustJump={connecting?.trustJump} onConnected={(...args) => { edit(undefined); onConnected(...args); }} onBack={() => { edit(undefined); setSingle(undefined); onCancelConnect(); }} />
      ) : (
        <main className={"machine-main " + (manage ? "managing" : "")}>
          <h1>{manage ? "Manage machines" : "Machines"}</h1>
          <div className="machine-tools">
            <input type="search" className="machine-find" aria-label="Find a machine" placeholder="Find a machine" value={query} onChange={e => { search(e.target.value); setPicked(new Set()); }} />
            {manage && <select className="mc-btn" aria-label="Tags" value={filter} onChange={e => { setFilter(e.target.value); setPicked(new Set()); }}>
              <option value="">All tags</option>{allTags.map(t => <option key={t}>{t}</option>)}
            </select>}
            {(manage || empty) && <>
              <button className="mc-btn" onClick={() => setImporting(true)}>Import</button>
              <button className="mc-btn" onClick={onNewServer}>+ Add machine</button>
            </>}
          </div>
          {loadError && <p role="alert">{loadError} <button className="mc-btn" onClick={refresh}>Retry</button></p>}
          {profiles && !rows.length && <p>{empty ? "Add or import your first machine." : "No matching machines"}</p>}
          <section className={manage ? "machine-list" : "machine-grid"}>
            {manage && <div className="machine-row headings">
              <input type="checkbox" aria-label="Select all visible machines" checked={!!rows.length && targets.length === rows.length} ref={el => { if(el) el.indeterminate = !!targets.length && targets.length < rows.length; }} onChange={e => setPicked(visibleSelection(allIds, e.target.checked))}/>
              <span>Machine</span><span>Account</span><span>Tags</span><span>Activity</span>
            </div>}
            {rows.map((r,i) => {
              const m = (r.s || r.p)!;
              const host = m.host + (m.port === 22 ? "" : ":"+m.port);
              const activity = r.s ? <Activity s={r.s}/> : r.pref.last ? timeAgo(r.pref.last) : "Saved";
              return <article key={r.id} className="machine-row">
                {manage && <input type="checkbox" aria-label={"Select "+r.name} checked={picked.has(r.id)} onChange={() => tick(r.id)}/>}
                <button className="machine-open" autoFocus={!manage && i===0} title={m.user+"@"+host} onClick={() => open(r)}>
                  <span className="machine-swatch" data-wall={walls[r.pref.wall]} aria-hidden="true" />
                  <span><b>{r.name}</b>
                    <small>{manage ? host : activity}</small>
                    {!manage && rows.some(x => x.id !== r.id && x.name === r.name) && <small>{m.user}@{host}</small>}
                  </span>
                </button>
                {!manage && r.pref.pinned && <span className="mc-pin">Pinned</span>}
                {manage && <>
                  <span>{m.user}</span>
                  <TagRow tags={tags[r.key] || []} onTags={next => setServerTags(r.key,next)}/>
                  <span>{activity}</span>
                </>}
                <button className="mc-more" aria-label={"Options for "+r.name} onClick={() => setMenu(r.id)}>•••</button>
              </article>;
            })}
          </section>
          {!manage && !!rows.length && <p className="mc-hint">← → Choose　　 Enter to open or resume</p>}
          {manage && !!targets.length && <div className="machine-tools bulk">
            {targets.length} selected
            <button className="mc-btn" onClick={() => add(true)}>Add tag</button>
            <button className="mc-btn" onClick={() => setAction("command")}>Run command</button>
            <button className="mc-btn" onClick={() => setAction("update")}>Update packages</button>
            <button className="mc-btn" onClick={() => setPicked(new Set())}>Clear selection</button>
          </div>}
        </main>
      )}
      {adding && <Modal title="Add tag" onClose={() => add(false)} footer={<button className="btn primary" disabled={!tag.trim()} onClick={async () => {
        for (const key of new Set(rows.filter(r => picked.has(r.id)).map(r => r.key)))
          await setServerTags(key, [...new Set([...(tags[key] || []),tag.trim()])]);
        setTag(""); add(false);
      }}>Add tag</button>}><input autoFocus maxLength={24} aria-label="Tag" value={tag} onChange={e => setTag(e.target.value)}/></Modal>}
      {selected && <Modal title={selected.name} onClose={() => setMenu("")} footer={<button className="btn" onClick={() => setMenu("")}>Done</button>}>
        <div className="login-fields">
          <label>Display name<input defaultValue={selected.pref.display} placeholder="Account name" onBlur={e => selected.pref.update({display:e.target.value.trim()})}/></label>
          <span>Wallpaper · {walls[selected.pref.wall]}</span>
          <div className="machine-palettes" role="group" aria-label="Wallpaper">
            {walls.map((name, i) => (
              <button className="mc-wall" key={name} title={name} aria-label={name}
                aria-pressed={selected.pref.wall === i} onClick={() => selected.pref.update({ wall: i })}>
                <span className="machine-swatch" data-wall={name} />
              </button>
            ))}
          </div>
          <button className="btn" onClick={() => selected.pref.update({pinned:!selected.pref.pinned})}>{selected.pref.pinned ? "Unpin" : "Pin machine"}</button>
          <TagRow tags={tags[selected.key] || []} onTags={next => setServerTags(selected.key,next)}/>
          {selected.p ? <>
            <button className="btn" onClick={() => { edit(selected.p); setMenu(""); }}>Edit machine</button>
            <button className="btn" onClick={() => { forget(selected.p!); setMenu(""); }}>Forget machine</button>
          </> : <button className="btn" onClick={() => { onCloseServer(selected.id); setMenu(""); }}>Disconnect</button>}
        </div>
      </Modal>}
      {action && <FleetApply kind={action} targets={targets} onClose={() => setAction(null)} />}
      {importing && <ImportServers onClose={() => setImporting(false)} onDone={refresh} />}
    </div>
  );
}
