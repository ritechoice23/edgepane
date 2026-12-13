import { useCallback, useEffect, useState } from "react";
import type { ConnectedReq, ConnectingState } from "../App.tsx";
import { api, errText } from "../api.ts";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import SysButtons from "../components/SysButtons.tsx";
import { useToast } from "../components/Toast.tsx";
import { resolveAccent } from "../lib/accent.ts";
import { forgetMeta, getMeta, osBrand, saveMeta, seedMeta } from "../lib/servermeta.ts";
import { Bell, fmtUptime } from "../os/TopBar.tsx";
import type { NotifAction } from "../os/registry.tsx";
import type { Connected, Profile, Session, SystemInfo } from "../types/core.ts";
import { useAlerts } from "../notifications.ts";
import { formatCombo, useBindings } from "../shortcuts.ts";
import { useThemePref } from "../theme.ts";
import edgePaneIcon from "../assets/edgepane.svg";
import Login from "./Login.tsx";
import FleetApply from "./FleetApply.tsx";
import type { FleetTarget } from "./FleetApply.tsx";
import ImportServers from "./ImportServers.tsx";

const tone = (pct: number, warn = 75, bad = 90) => (pct >= bad ? "bad" : pct >= warn ? "warn" : "ok");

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

interface CardTagging {
  selected: boolean;
  onSelect: () => void;
  tags: string[];
  onTags: (next: string[]) => void;
}

function OpenCard({ s, recent, onEnter, onClose, tagging }: { s: Session; recent: boolean; onEnter: (id: string) => void; onClose: (id: string) => void; tagging: CardTagging }) {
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

  const crit = alerts.some((a) => a.severity === "crit");
  const down = info === false || alerts.some((a) => a.kind === "offline");
  const state = down ? "bad" : alerts.length ? (crit ? "bad" : "warn") : "ok";
  const note = down ? "Not responding" : alerts.length ? `${alerts.length} ${alerts.length === 1 ? "alert" : "alerts"}` : "";
  const sys = info || null;
  const cpus = Number(sys?.cpus) || 1;
  const load = parseFloat(sys?.load ?? "") || 0;
  const mem = Number(sys?.memPct);
  const disk = Number(sys?.diskPct);
  const os = sys?.os || (s.profileId ? getMeta(s.profileId)?.os : undefined);
  const stat = (label: string, value: string, t: string, title?: string) => (
    <div title={title}>
      <dt>{label}</dt>
      <dd className={t}>{value}</dd>
    </div>
  );

  return (
    <article className={`srv-big ${state === "ok" ? "" : state} ${recent ? "recent" : ""} ${tagging.selected ? "picked" : ""}`} data-accent={s.accent}>
      <header>
        <input type="checkbox" className="srv-pick" checked={tagging.selected} onChange={tagging.onSelect} aria-label={`Select ${s.label} for actions on several servers`} title="Select, to run a command or update packages on several servers" />
        <BrandIcon id={osBrand(os)} size={36} />
        <div className="srv-big-id">
          <h2>
            <i className={`dot ${state}`} />
            {s.label}
          </h2>
          <p>
            {s.user}@{sys?.ip || s.host}
            {os ? ` · ${os}` : ""}
          </p>
        </div>
        <button className="btn primary sm" onClick={() => onEnter(s.id)}>
          Open
        </button>
        <button className="icon-btn" title="Disconnect" aria-label={`Disconnect ${s.label}`} onClick={() => onClose(s.id)}>
          <UiIcon name="close" size={13} />
        </button>
      </header>
      <dl className="srv-facts">
        {stat("CPU", info ? load.toFixed(2) : "–", info ? tone((load / cpus) * 100) : "", info ? `Load average on ${cpus} ${cpus === 1 ? "core" : "cores"}` : "")}
        {stat("Memory", info ? `${mem}%` : "–", info ? tone(mem) : "", sys?.mem)}
        {stat("Disk", info ? `${disk}%` : "–", info ? tone(disk) : "", sys?.disk)}
        {stat("Uptime", info ? fmtUptime(info.upsecs) : "–", "", sys?.kernel)}
      </dl>
      {(note || alerts.length > 0) && (
        <div className={`srv-alert ${state}`}>
          {alerts[0]?.message || note}
          {alerts.length > 1 && <em> +{alerts.length - 1} more</em>}
        </div>
      )}
      <TagRow tags={tagging.tags} onTags={tagging.onTags} />
    </article>
  );
}

function SavedCard({ p, onConnect, onForget, tagging }: { p: Profile; onConnect: (p: Profile) => void; onForget: (p: Profile) => void; tagging: CardTagging }) {
  const meta = getMeta(p.id);
  return (
    <article className={`srv-big offline ${tagging.selected ? "picked" : ""}`} data-accent={resolveAccent(p.id, p.accent)} onDoubleClick={() => onConnect(p)}>
      <header>
        <input type="checkbox" className="srv-pick" checked={tagging.selected} onChange={tagging.onSelect} onDoubleClick={(e) => e.stopPropagation()} aria-label={`Select ${p.name} for actions on several servers`} title="Select, to run a command or update packages on several servers. It connects by itself if needed." />
        <BrandIcon id={osBrand(meta?.os)} size={36} />
        <div className="srv-big-id">
          <h2>
            <i className="dot off" />
            {p.name}
          </h2>
          <p>
            {p.user}@{meta?.ip || p.host}
            {p.port !== 22 ? `:${p.port}` : ""}
            {meta?.os ? ` · ${meta.os}` : ""}
          </p>
        </div>
        <button className="btn primary sm" onClick={() => onConnect(p)}>
          Sign in
        </button>
        <button className="icon-btn" title="Forget this server" aria-label={`Forget ${p.name}`} onClick={() => onForget(p)}>
          <UiIcon name="trash" size={14} />
        </button>
      </header>
      <div className="srv-offline-note">{meta?.seen ? `Last seen ${timeAgo(meta.seen)}` : "Not connected yet"}</div>
      <TagRow tags={tagging.tags} onTags={tagging.onTags} />
    </article>
  );
}

function greeting() {
  const h = new Date().getHours();
  return h < 5 ? "Working late" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening";
}

/** The first page: your servers. Everything about the app itself lives in Settings. */
export interface HomeProps {
  sessions: Session[];
  recentSessionId: string | null;
  connecting: ConnectingState | null;
  onEnter: (id: string) => void;
  onCloseServer: (id: string) => void;
  onForgotten: (profileId: string) => void;
  onConnectProfile: (p: Profile) => void;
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

  const refresh = useCallback(
    () =>
      api
        .profilesList()
        .then((l) => (seedMeta(l), setProfiles(l)))
        .catch(() => setProfiles([])),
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
      toast(`Forgot ${p.name}`);
      refresh();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const openIds = new Set(sessions.map((s) => s.profileId));
  const saved = (profiles || []).filter((p) => !openIds.has(p.id));
  const empty = profiles && sessions.length === 0 && saved.length === 0;
  const allTags = [...new Set([...sessions.flatMap((s) => tags[s.key] || []), ...saved.flatMap((p) => tags[serverKey(p.user, p.host, p.port)] || [])])].sort();
  const visible = filter ? sessions.filter((s) => (tags[s.key] || []).includes(filter)) : sessions;
  const savedKey = (p: Profile) => serverKey(p.user, p.host, p.port);
  const savedShown = saved.filter((p) => !filter || (tags[savedKey(p)] || []).includes(filter));
  const targets: FleetTarget[] = [
    ...visible.filter((s) => picked.has(s.id)).map((s) => ({ id: s.id, label: `${s.label} (${s.user}@${s.host}:${s.port})` })),
    ...savedShown.filter((p) => picked.has("p:" + p.id)).map((p) => ({ profile: p, label: `${p.name} (${p.user}@${p.host}:${p.port})` })),
  ];
  const allIds = [...visible.map((s) => s.id), ...savedShown.map((p) => "p:" + p.id)];

  return (
    <div className="home">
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
          <SysButtons />
        </div>
      </div>

      {connecting ? (
        <Login key={connecting.profile?.id || "new"} initial={connecting.profile} initialError={connecting.error} initialTrust={connecting.trust} initialTrustJump={connecting.trustJump} onConnected={onConnected} onBack={onCancelConnect} />
      ) : (
        <main className="home-main">
          <div className="home-wrap">
            {empty ? (
              <div className="home-hero">
                <img src={edgePaneIcon} alt="" width="72" height="72" />
                <h1>Use any Linux server like a desktop</h1>
                <p>Files, terminal, services, firewall and more, over a plain SSH connection. Nothing to install on the server.</p>
                <button className="btn primary big" onClick={onNewServer}>
                  <UiIcon name="plus" size={15} /> Add your first server
                </button>
                <button className="login-edit" onClick={() => setImporting(true)}>
                  or import from your SSH config
                </button>
              </div>
            ) : (
              <>
                <header className="home-head">
                  <div>
                    <h1>{greeting()}</h1>
                    <p>{sessions.length ? `${sessions.length} open · ` : ""}{(profiles || []).length} {(profiles || []).length === 1 ? "server" : "servers"} saved</p>
                  </div>
                  <div className="home-head-actions">
                    <button className="btn" onClick={() => setImporting(true)} title="Add servers from your SSH config, PuTTY, FileZilla or a CSV/JSON file">
                      Import servers
                    </button>
                    <button className="btn primary" onClick={onNewServer} title={formatCombo(keys.newServer)}>
                      <UiIcon name="plus" size={14} /> Add server
                    </button>
                  </div>
                </header>

                {(sessions.length > 0 || saved.length > 0) && (
                  <div className="open-head">
                    {allTags.length > 0 && (
                      <div className="open-filter">
                        {allTags.map((t) => (
                          <button key={t} className={`pill ${filter === t ? "ok" : ""}`} aria-pressed={filter === t} onClick={() => {
                            setPicked(new Set());
                            setFilter(filter === t ? "" : t);
                          }} title="Show only servers with this tag">
                            {t}
                          </button>
                        ))}
                        {filter && (
                          <button className="pill" onClick={() => setPicked(new Set(allIds))} title="Select every server with this tag">
                            select all {filter}
                          </button>
                        )}
                      </div>
                    )}
                    <div className="open-bulk">
                      <span className="muted small">{targets.length ? `${targets.length} selected` : "Tick servers to act on several at once"}</span>
                      <button className="btn sm ghost" onClick={() => setPicked(targets.length ? new Set() : new Set(allIds))}>
                        {targets.length ? "Clear" : "Select all"}
                      </button>
                      <button className="btn sm" disabled={!targets.length} onClick={() => setAction("command")}>
                        Run command…
                      </button>
                      <button className="btn sm" disabled={!targets.length} onClick={() => setAction("update")}>
                        Update packages…
                      </button>
                    </div>
                  </div>
                )}

                {sessions.length > 0 && (
                  <section className="home-sec">
                    <h2>Open now</h2>
                    <div className="srv-big-grid">
                      {visible.map((s) => (
                        <OpenCard key={s.id} s={s} recent={s.id === recentSessionId} onEnter={onEnter} onClose={onCloseServer} tagging={{ selected: picked.has(s.id), onSelect: () => tick(s.id), tags: tags[s.key] || [], onTags: (n) => setServerTags(s.key, n) }} />
                      ))}
                    </div>
                  </section>
                )}

                {saved.length > 0 && (
                  <section className="home-sec">
                    <h2>{sessions.length ? "Other servers" : "Your servers"}</h2>
                    <div className="srv-big-grid">
                      {savedShown.map((p) => (
                        <SavedCard key={p.id} p={p} onConnect={onConnectProfile} onForget={forget} tagging={{ selected: picked.has("p:" + p.id), onSelect: () => tick("p:" + p.id), tags: tags[savedKey(p)] || [], onTags: (n) => setServerTags(savedKey(p), n) }} />
                      ))}
                    </div>
                  </section>
                )}
              </>
            )}
          </div>
        </main>
      )}
      {action && <FleetApply kind={action} targets={targets} onClose={() => setAction(null)} />}
      {importing && <ImportServers onClose={() => setImporting(false)} onDone={refresh} />}
    </div>
  );
}
