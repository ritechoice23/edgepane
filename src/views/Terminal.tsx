import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { api, listen } from "../api.ts";
import { termTheme } from "../theme.ts";

const quote = (s) => `'${s.replace(/'/g, "'\\''")}'`;

/** One shell per window. `cwd` starts the shell in a folder (e.g. "Terminal here"). */
export default function Terminal({ session, winId, cwd, active, focused, setTitle }) {
  const host = useRef(null);
  const fitRef = useRef(null);
  const xtermRef = useRef(null);

  useEffect(() => {
    const term = winId;
    const xterm = new XTerm({
      fontFamily: "Cascadia Mono, Consolas, monospace",
      fontSize: 14,
      cursorBlink: true,
      theme: termTheme(),
    });
    const fit = new FitAddon();
    xterm.loadAddon(fit);
    xterm.open(host.current);
    fit.fit();
    fitRef.current = fit;
    xtermRef.current = xterm;

    const onTheme = () => (xterm.options.theme = termTheme());
    window.addEventListener("themechange", onTheme);

    const unsubs = [];
    let closed = false;

    (async () => {
      unsubs.push(
        await listen("shell-data", (e) => {
          if (e.payload.term !== term) return;
          xterm.write(Uint8Array.from(atob(e.payload.data), (c) => c.charCodeAt(0)));
        })
      );
      unsubs.push(
        await listen("shell-closed", (e) => {
          if (e.payload.term !== term) return;
          closed = true;
          xterm.write("\r\n\x1b[90m[session closed]\x1b[0m\r\n");
        })
      );
      try {
        await api.shellOpen(session.id, term, xterm.cols, xterm.rows);
        if (cwd) api.shellInput(session.id, term, ` cd ${quote(cwd)} && clear\n`);
      } catch (err) {
        xterm.write(`\x1b[31m${err}\x1b[0m\r\n`);
      }
    })();

    const title = xterm.onTitleChange((t) => t && setTitle(`Terminal — ${t}`));
    const data = xterm.onData((d) => api.shellInput(session.id, term, d).catch(() => {}));
    const resize = xterm.onResize(({ cols, rows }) => api.shellResize(session.id, term, cols, rows).catch(() => {}));
    const ro = new ResizeObserver(() => host.current?.offsetParent && fit.fit());
    ro.observe(host.current);

    return () => {
      ro.disconnect();
      window.removeEventListener("themechange", onTheme);
      title.dispose();
      data.dispose();
      resize.dispose();
      unsubs.forEach((u) => u());
      if (!closed) api.shellClose(session.id, term).catch(() => {});
      xterm.dispose();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [winId, session.id]);

  useEffect(() => {
    if (active) setTimeout(() => fitRef.current?.fit(), 0);
  }, [active]);

  useEffect(() => {
    if (focused && active) xtermRef.current?.focus();
  }, [focused, active]);

  return (
    <div className="term-wrap">
      <div className="term-host" ref={host} />
    </div>
  );
}
