import { useEffect, useMemo, useRef, useState } from "react";
import { APPS, AppIcon } from "./registry.jsx";

/** Ctrl/Cmd+Space launcher: apps, places, and "open this path". */
export default function Spotlight({ session, openApp, onHome, onDisconnect, onClose }) {
  const [q, setQ] = useState("");
  const [i, setI] = useState(0);
  const input = useRef(null);

  useEffect(() => input.current?.focus(), []);

  const all = useMemo(() => {
    const apps = Object.entries(APPS)
      .filter(([, a]) => a.desktop)
      .map(([id, a]) => ({ key: id, label: a.title, sub: "Application", app: id, run: () => openApp(id) }));
    const places = [
      ["Home", session.home],
      ["Computer", "/"],
      ["/etc", "/etc"],
      ["/var/log", "/var/log"],
      ["/var/www", "/var/www"],
      ["/opt", "/opt"],
    ].map(([label, p]) => ({ key: "p" + p, label, sub: `Open ${p} in Files`, app: "files", run: () => openApp("files", { startPath: p }) }));
    const home = [["servers", "Home: all servers", "Servers and open sessions", "monitor"], ["notifications", "Notifications", "Alerts and requests", "monitor"], ["agents", "AI agents", "Set up Claude Code, Codex, OpenCode", "monitor"], ["preferences", "Preferences", "Data folder, monitoring, alerts", "monitor"], ["shortcuts", "Keyboard Shortcuts", "See and change keys", "monitor"]].map(([p, label, sub, app]) => ({ key: "h" + p, label, sub, app, run: () => onHome(p) }));
    return [...apps, ...home, ...places, { key: "dc", label: "Disconnect", sub: "Sign out of this server", app: "monitor", run: onDisconnect }];
  }, [session.home, openApp, onHome, onDisconnect]);

  const results = useMemo(() => {
    const t = q.trim().toLowerCase();
    const list = t ? all.filter((r) => r.label.toLowerCase().includes(t) || r.sub.toLowerCase().includes(t)) : all.slice(0, 6);
    if (q.trim().startsWith("/"))
      list.unshift({ key: "path", label: q.trim(), sub: "Open folder in Files", app: "files", run: () => openApp("files", { startPath: q.trim() }) });
    return list;
  }, [q, all, openApp]);

  const choose = (r) => {
    onClose();
    r?.run();
  };

  const onKey = (e) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") (e.preventDefault(), setI((i + 1) % Math.max(results.length, 1)));
    else if (e.key === "ArrowUp") (e.preventDefault(), setI((i - 1 + results.length) % Math.max(results.length, 1)));
    else if (e.key === "Enter") choose(results[i]);
  };

  return (
    <div className="spot-wrap" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="spot">
        <div className="spot-input">
          <span className="spot-glass">⌕</span>
          <input
            ref={input}
            value={q}
            placeholder="Spotlight Search"
            onChange={(e) => (setQ(e.target.value), setI(0))}
            onKeyDown={onKey}
          />
        </div>
        {results.length > 0 && (
          <div className="spot-list">
            {results.map((r, n) => (
              <div key={r.key} className={`spot-row ${n === i ? "on" : ""}`} onMouseEnter={() => setI(n)} onClick={() => choose(r)}>
                <AppIcon app={r.app} size={28} />
                <div>
                  <div>{r.label}</div>
                  <div className="small spot-sub">{r.sub}</div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
