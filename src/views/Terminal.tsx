import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { api, listen } from "../api.ts";
import { termTheme } from "../theme.ts";
import type { AppViewProps } from "../os/registry.tsx";

/** Payload of the shell-data / shell-closed events (`data` is base64, only present on shell-data). */
interface ShellEvent {
  term: string;
  data: string;
}

export interface TerminalProps extends AppViewProps {
  /** start the shell in this folder */
  cwd?: string;
}

const quote = (s: string) => `'${s.replace(/'/g, "'\\''")}'`;

/** One shell per window. `cwd` starts the shell in a folder (e.g. "Terminal here"). */
export default function Terminal({ session, winId, cwd, cmd, active, focused, setTitle }: TerminalProps) {
  const host = useRef<HTMLDivElement>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const xtermRef = useRef<XTerm | null>(null);

  useEffect(() => {
    const term = winId;
    const el = host.current;
    if (!el) return;
    const xterm = new XTerm({
      fontFamily: "Cascadia Mono, Consolas, monospace",
      fontSize: 14,
      cursorBlink: true,
      theme: termTheme(),
    });
    const fit = new FitAddon();
    xterm.loadAddon(fit);
    xterm.open(el);
    fit.fit();
    fitRef.current = fit;
    xtermRef.current = xterm;

    const onTheme = () => (xterm.options.theme = termTheme());
    window.addEventListener("themechange", onTheme);

    const unsubs: (() => void)[] = [];
    let closed = false;

    (async () => {
      unsubs.push(
        await listen<ShellEvent>("shell-data", (e) => {
          if (e.payload.term !== term) return;
          xterm.write(Uint8Array.from(atob(e.payload.data), (c) => c.charCodeAt(0)));
        })
      );
      unsubs.push(
        await listen<ShellEvent>("shell-closed", (e) => {
          if (e.payload.term !== term) return;
          closed = true;
          xterm.write("\r\n\x1b[90m[session closed]\x1b[0m\r\n");
        })
      );
      try {
        await api.shellOpen(session.id, term, xterm.cols, xterm.rows);
        if (cwd) api.shellInput(session.id, term, ` cd ${quote(cwd)} && clear\n`);
        if (cmd) api.shellInput(session.id, term, ` ${cmd}\n`);
      } catch (err) {
        xterm.write(`\x1b[31m${err}\x1b[0m\r\n`);
      }
    })();

    const title = xterm.onTitleChange((t) => t && setTitle(`Terminal — ${t}`));
    const data = xterm.onData((d) => api.shellInput(session.id, term, d).catch(() => {}));
    const resize = xterm.onResize(({ cols, rows }) => api.shellResize(session.id, term, cols, rows).catch(() => {}));
    const ro = new ResizeObserver(() => host.current?.offsetParent && fit.fit());
    ro.observe(el);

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
