import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { APP_LIST, AppIcon } from "./registry.tsx";
import type { AppId, OpenApp } from "./registry.tsx";
import type { Service, Session } from "../types/core.ts";
import type { Site } from "../types/manage.ts";
import type { Pm2Proc } from "../types/ops.ts";
import type { UserRow } from "../types/security.ts";
import { api } from "../api.ts";
import { openWebsiteWorkspace, preferredLog, serviceLogQuery } from "../lib/related.ts";

/** Search everything: apps and settings instantly, then (as you type) services, websites, users, files and log lines on the server. */

const MIN_REMOTE = 2; // characters before we ask the server anything
const CACHE_MS = 60_000;
interface Lists {
  services: Service[];
  sites: Site[];
  users: UserRow[];
  apps: Pm2Proc[];
}
interface CachedLists extends Lists {
  at: number;
}

interface Row {
  key: string;
  group: string;
  label: string;
  sub: string;
  app: AppId;
  raw?: boolean;
  run: () => void;
}

const cache = new Map<string, CachedLists>(); // server id -> { at, services, sites, users }

async function loadLists(id: string, user: string): Promise<CachedLists> {
  const hit = cache.get(id);
  if (hit && Date.now() - hit.at < CACHE_MS) return hit;
  // PM2 apps of the signed-in account; a server without PM2 just has none
  const [services, sites, users, apps] = await Promise.allSettled([api.servicesList(id), api.sitesList(id), api.usersList(id), api.pm2List(id, user)]);
  const v: CachedLists = {
    at: Date.now(),
    services: services.status === "fulfilled" ? services.value : [],
    sites: sites.status === "fulfilled" ? sites.value.sites : [],
    users: users.status === "fulfilled" ? users.value.users || [] : [],
    apps: apps.status === "fulfilled" ? apps.value.procs : [],
  };
  cache.set(id, v);
  return v;
}

/** One entry per app: a cluster app is several PM2 processes under one name. */
function nodeApps(procs: Pm2Proc[]): Pm2Proc[] {
  const seen = new Set<string>();
  return procs.filter((p) => !seen.has(p.name) && seen.add(p.name));
}

const has = (t: string, ...fields: unknown[]) => fields.some((f) => f && String(f).toLowerCase().includes(t));
const dirname = (p: string) => p.replace(/\/[^/]*$/, "") || "/";
const SRC = /^\[([^\]]{1,24})\] /;
const TS = /^(\d{4}-\d\d-\d\dT[\d:]+)\S*\s+/;

/** Wrap the matching part of `text` so the eye lands on why it matched. */
function Hit({ text, q }: { text: string; q: string }) {
  const i = q ? text.toLowerCase().indexOf(q.toLowerCase()) : -1;
  if (i < 0) return text;
  return (
    <>
      {text.slice(0, i)}
      <mark>{text.slice(i, i + q.length)}</mark>
      {text.slice(i + q.length)}
    </>
  );
}

export interface SpotlightProps {
  session: Session;
  elevated: boolean;
  openApp: OpenApp;
  onHome: () => void;
  onSettings: (section?: string) => void;
  onDisconnect: () => void;
  onClose: () => void;
}

export default function Spotlight({ session, elevated, openApp, onHome, onSettings, onDisconnect, onClose }: SpotlightProps) {
  const [q, setQ] = useState("");
  const [i, setI] = useState(0);
  const [lists, setLists] = useState<Lists>({ services: [], sites: [], users: [], apps: [] });
  const [files, setFiles] = useState<string[]>([]);
  const [logs, setLogs] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const seq = useRef(0);
  const t = q.trim().toLowerCase();

  useEffect(() => input.current?.focus(), []);
  useEffect(() => {
    let live = true;
    loadLists(session.id, session.user).then((v) => live && setLists(v));
    return () => {
      live = false;
    };
  }, [session.id]);

  // Files and log lines live on the server: ask only once typing pauses, and ignore answers that are already stale.
  useLayoutEffect(() => {
    const n = ++seq.current;
    setFiles([]);
    setLogs([]);
    if (t.length < MIN_REMOTE || t.startsWith("/")) {
      setBusy(false);
      return;
    }
    setBusy(true);
    const timer = setTimeout(async () => {
      const [f, l] = await Promise.allSettled([
        api.findPaths(session.id, q.trim(), elevated),
        api.logsQuery(session.id, { unit: "", priority: null, since: "", text: q.trim(), lines: 50, file: "*", sudo: elevated }),
      ]);
      if (n !== seq.current) return;
      setFiles(f.status === "fulfilled" ? f.value : []);
      setLogs(l.status === "fulfilled" ? l.value.split("\n").filter((x) => x.trim() && !x.startsWith("-- ")) : []);
      setBusy(false);
    }, 350);
    return () => {
      clearTimeout(timer);
      seq.current++;
    };
  }, [q, t, session.id, elevated]);

  const base = useMemo(() => {
    const apps: Row[] = APP_LIST
      .filter(([, a]) => a.desktop)
      .map(([id, a]) => ({ key: id, group: "Apps", label: a.title, sub: "Application", app: id, run: () => openApp(id) }));
    const places: Row[] = ([
      ["Home", session.home],
      ["Computer", "/"],
      ["/etc", "/etc"],
      ["/var/log", "/var/log"],
      ["/var/www", "/var/www"],
      ["/opt", "/opt"],
    ] as [string, string][]).map(([label, p]) => ({ key: "p" + p, group: "Places", label, sub: `Open ${p} in Files`, app: "files", run: () => openApp("files", { startPath: p }) }));
    const go: Row[] = ([
      ["Home: all servers", "Back to your servers", () => onHome()],
      ["Settings", "AI agents, alerts, data, appearance", () => onSettings()],
      ["Keyboard Shortcuts", "See and change keys", () => onSettings("shortcuts")],
      ["AI agents", "Set up Claude Code, Codex, OpenCode", () => onSettings("agents")],
      ["Connections", "GitHub and other accounts", () => onSettings("connections")],
      ["Disconnect", "Sign out of this server", onDisconnect],
    ] as [string, string, () => void][]).map(([label, sub, run]) => ({ key: "h" + label, group: "Actions", label, sub, app: "monitor", run }));
    return [...apps, ...go, ...places];
  }, [session.home, openApp, onHome, onSettings, onDisconnect]);

  const results = useMemo(() => {
    if (!t) return base.slice(0, 6).map((r) => ({ ...r, group: "Suggestions" }));
    const out: Row[] = base.filter((r) => has(t, r.label, r.sub));
    if (q.trim().startsWith("/")) out.unshift({ key: "path", group: "Go to", label: q.trim(), sub: "Open folder in Files", app: "files", run: () => openApp("files", { startPath: q.trim() }) });

    const word = (x: string) => x.toLowerCase().includes(t);
    lists.services
      .filter((s) => has(t, s.unit, s.description))
      .slice(0, 5)
      .forEach((s) => {
        out.push({ key: "s" + s.unit, group: "Services", label: s.unit.replace(/\.service$/, ""), sub: `${s.active}${s.sub ? ` (${s.sub})` : ""}${s.description ? ` · ${s.description}` : ""}`, app: "services", run: () => openApp("services", { unit: s.unit }) });
        out.push({ key: "sl" + s.unit, group: "Services", label: `${s.unit.replace(/\.service$/, "")} logs`, sub: "Open its journal in Logs", app: "logs", run: () => openApp("logs", { query: serviceLogQuery(s.unit) }) });
      });
    lists.sites
      .filter((s) => has(t, s.name, s.root, s.upstream, ...(s.domains || [])))
      .slice(0, 5)
      .forEach((s) => {
        out.push({ key: "w" + s.id, group: "Websites", label: s.domains?.[0] || s.name, sub: `${s.enabled ? "Enabled" : "Disabled"} · ${s.kind || s.server}${s.root ? ` · ${s.root}` : ""}`, app: "websites", run: () => openApp("websites", { siteId: s.id }) });
        const log = preferredLog(s.logs);
        out.push({ key: "wc" + s.id, group: "Websites", label: `${s.domains?.[0] || s.name} ${log ? "config + logs" : "config + service logs"}`, sub: `${s.file} beside ${log?.file ?? "the shared web service journal"}`, app: "editor", run: () => openWebsiteWorkspace(s, openApp) });
      });
    nodeApps(lists.apps)
      .filter((a) => has(t, a.name, a.cwd, a.script, ...a.ports.map((p) => `:${p}`)))
      .slice(0, 5)
      .forEach((a) => out.push({ key: "n" + a.name, group: "Node apps", label: a.name, sub: [a.status, a.ports.length ? a.ports.map((p) => `:${p}`).join(" ") : "", a.cwd].filter(Boolean).join(" · "), app: "pm2", run: () => openApp("pm2", { pm2Name: a.name }) }));
    lists.users
      .filter((u) => word(u.name) || has(t, u.fullName, u.home))
      .slice(0, 4)
      .forEach((u) => out.push({ key: "u" + u.name, group: "Users", label: u.name, sub: u.system ? "System account" : "User account", app: "users", run: () => openApp("users", { userName: u.name }) }));
    files.slice(0, 12).forEach((p) =>
      out.push({ key: "f" + p, group: "Files", label: p.split("/").pop() || p, sub: dirname(p), app: "files", run: () => openApp("files", { startPath: dirname(p), revealName: p.split("/").pop() }) })
    );
    if (t.length >= MIN_REMOTE && !t.startsWith("/")) {
      logs.slice(-6).reverse().forEach((l, n) => {
        const sm = SRC.exec(l);
        const rest = sm ? l.slice(sm[0].length) : l;
        const m = TS.exec(rest);
        out.push({
          key: "l" + n + l,
          group: "Logs",
          label: (m ? rest.slice(m[0].length) : rest).trim(),
          sub: [sm?.[1], m?.[1].replace("T", " ")].filter(Boolean).join(" · "),
          app: "logs",
          raw: true,
          run: () => openApp("logs", { query: { file: "*", text: q.trim() } }),
        });
      });
      out.push({ key: "all-logs", group: "Logs", label: `Search all logs for “${q.trim()}”`, sub: "Journal and every log file, in Logs", app: "logs", run: () => openApp("logs", { query: { file: "*", text: q.trim() } }) });
    }
    return out;
  }, [t, q, base, lists, files, logs, openApp]);

  // Keep the highlighted row in view while arrowing through a long list.
  useEffect(() => {
    list.current?.querySelector(".spot-row.on")?.scrollIntoView({ block: "nearest" });
  }, [i, results]);

  const cur = Math.min(i, Math.max(results.length - 1, 0));
  const choose = (r: Row | undefined) => {
    if (!r) return;
    onClose();
    r.run();
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") (e.preventDefault(), setI((cur + 1) % Math.max(results.length, 1)));
    else if (e.key === "ArrowUp") (e.preventDefault(), setI((cur - 1 + results.length) % Math.max(results.length, 1)));
    else if (e.key === "Enter") choose(results[cur]);
  };

  let last = "";
  return (
    <div className="spot-wrap" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="spot">
        <div className="spot-input">
          <span className="spot-glass">⌕</span>
          <input ref={input} value={q} placeholder="Search apps, files, logs, services, websites…" onChange={(e) => (setQ(e.target.value), setI(0))} onKeyDown={onKey} />
          {busy && <span className="spot-busy" title="Searching the server" />}
        </div>
        {results.length > 0 && (
          <div className="spot-list" ref={list}>
            {results.map((r, n) => {
              const head = r.group !== last ? r.group : null;
              last = r.group;
              return (
                <div key={r.key}>
                  {head && <div className="spot-group">{head}</div>}
                  <div className={`spot-row ${n === cur ? "on" : ""}`} onMouseEnter={() => setI(n)} onClick={() => choose(r)}>
                    <AppIcon app={r.app} size={28} />
                    <div className="spot-text">
                      <div className={`spot-label ${r.raw ? "mono" : ""}`}>
                        <Hit text={r.label} q={t.startsWith("/") ? "" : q.trim()} />
                      </div>
                      <div className="small spot-sub">{r.sub}</div>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
        {t && results.length === 0 && !busy && <div className="spot-empty">Nothing found for “{q.trim()}”</div>}
      </div>
    </div>
  );
}
