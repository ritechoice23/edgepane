import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { api, errText, listen } from "../api.ts";
import { termTheme } from "../theme.ts";
import { copyText, readClipboard } from "../lib/clipboard.ts";
import { sudoPromptUser, switchUserCommand } from "../lib/termsudo.ts";
import ContextMenu from "../components/ContextMenu.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import Modal from "../components/Modal.tsx";
import { UserList } from "../components/UserList.tsx";
import { useToast } from "../components/Toast.tsx";
import { SudoPrompt } from "./terminal/SudoPrompt.tsx";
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

/** What a right-click does: copy a selection or paste (like Windows Terminal), or always show the menu. */
type RightClick = "paste" | "menu";
const RC_KEY = "edgepane.term.rightClick";
const readRc = (): RightClick => (localStorage.getItem(RC_KEY) === "menu" ? "menu" : "paste");

/** One shell per window. `cwd` starts the shell in a folder (e.g. "Terminal here"). */
export default function Terminal({ session, winId, cwd, cmd, active, focused, setTitle }: TerminalProps) {
  const toast = useToast();
  const host = useRef<HTMLDivElement>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const xtermRef = useRef<XTerm | null>(null);
  const tail = useRef("");
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [rc, setRc] = useState<RightClick>(readRc);
  const rcRef = useRef(rc);
  rcRef.current = rc;
  // the account sudo is asking a password for, while its prompt is the last thing on screen
  const [ask, setAsk] = useState<string | null>(null);
  const askRef = useRef<string | null>(null);
  askRef.current = ask;
  const [picking, setPicking] = useState(false);

  // Shell events are shared across desktops, whose window ids each start at w1.
  const term = `${session.id}:${winId}`;
  const send = useCallback((text: string) => api.shellInput(session.id, term, text).catch(() => {}), [session.id, term]);

  const copySelection = useCallback(async () => {
    const x = xtermRef.current;
    const text = x?.getSelection();
    if (!x || !text) return;
    if (await copyText(text)) x.clearSelection();
    else toast("Could not copy. Try Ctrl+Shift+C.", "error");
  }, [toast]);

  const pasteClipboard = useCallback(async () => {
    const x = xtermRef.current;
    if (!x) return;
    const text = await readClipboard();
    if (text === null) return toast("The clipboard could not be read here. Press Ctrl+V to paste instead.", "error");
    // paste() handles newlines and bracketed-paste mode, exactly like a real paste
    if (text) x.paste(text);
    x.focus();
  }, [toast]);

  const fillSudo = useCallback(async () => {
    await api.shellSudoFill(session.id, term);
    tail.current = "";
    setAsk(null);
    xtermRef.current?.focus();
  }, [session.id, term]);
  const fillRef = useRef(fillSudo);
  fillRef.current = fillSudo;

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const xterm = new XTerm({
      fontFamily: '"SF Mono", Menlo, "Cascadia Mono", Consolas, "DejaVu Sans Mono", "Liberation Mono", monospace',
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

    // xterm turns Ctrl+C / Ctrl+V into control characters and swallows the browser's own copy and paste, so the
    // clipboard keys are decided here:
    //  - Ctrl+C copies when something is selected (and otherwise still interrupts the program, as in any terminal)
    //  - Ctrl+Shift+C / Ctrl+Insert always copy
    //  - Ctrl+V, Ctrl+Shift+V and Shift+Insert paste (the browser delivers the text; xterm just must not eat the key)
    //  - Ctrl+Enter types the saved sudo password while sudo's prompt is showing
    xterm.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      const key = e.key.toLowerCase();
      const mod = e.ctrlKey || e.metaKey;
      if (e.ctrlKey && e.key === "Enter" && askRef.current) {
        e.preventDefault();
        fillRef.current().catch((err) => toast(errText(err), "error"));
        return false;
      }
      if ((mod && e.shiftKey && key === "c") || (e.ctrlKey && e.key === "Insert") || (mod && !e.shiftKey && !e.altKey && key === "c" && xterm.hasSelection())) {
        e.preventDefault();
        void copySelection();
        return false;
      }
      if ((mod && !e.altKey && key === "v") || (e.shiftKey && e.key === "Insert")) return false;
      return true;
    });

    const onTheme = () => (xterm.options.theme = termTheme());
    window.addEventListener("themechange", onTheme);

    const unsubs: (() => void)[] = [];
    let disposed = false;
    let opened = false;
    let closed = false;
    const decoder = new TextDecoder();

    (async () => {
      try {
        const offData = await listen<ShellEvent>("shell-data", (e) => {
          if (disposed || e.payload.term !== term) return;
          const bytes = Uint8Array.from(atob(e.payload.data), (c) => c.charCodeAt(0));
          xterm.write(bytes);
          // watch for sudo's password prompt (only the end of the output counts)
          tail.current = (tail.current + decoder.decode(bytes, { stream: true })).slice(-400);
          const who = sudoPromptUser(tail.current);
          setAsk(who && who === session.user && !session.isRoot ? who : null);
        });
        if (disposed) return offData();
        unsubs.push(offData);
        const offClosed = await listen<ShellEvent>("shell-closed", (e) => {
          if (disposed || e.payload.term !== term) return;
          closed = true;
          setAsk(null);
          xterm.write("\r\n\x1b[90m[session closed]\x1b[0m\r\n");
        });
        if (disposed) return offClosed();
        unsubs.push(offClosed);
        await api.shellOpen(session.id, term, xterm.cols, xterm.rows);
        opened = true;
        if (disposed) return await api.shellClose(session.id, term);
        if (cwd) await api.shellInput(session.id, term, ` cd ${quote(cwd)} && clear\n`);
        if (cmd && !disposed && !closed) await api.shellInput(session.id, term, ` ${cmd}\n`);
      } catch (err) {
        if (!disposed) xterm.write(`\x1b[31m${err}\x1b[0m\r\n`);
      }
    })();

    const title = xterm.onTitleChange((t) => t && setTitle(`Terminal — ${t}`));
    const data = xterm.onData((d) => {
      // typing (the password included) answers the prompt: stop offering to fill it
      if (askRef.current) {
        tail.current = "";
        setAsk(null);
      }
      api.shellInput(session.id, term, d).catch(() => {});
    });
    const resize = xterm.onResize(({ cols, rows }) => api.shellResize(session.id, term, cols, rows).catch(() => {}));
    const ro = new ResizeObserver(() => host.current?.offsetParent && fit.fit());
    ro.observe(el);

    return () => {
      disposed = true;
      ro.disconnect();
      window.removeEventListener("themechange", onTheme);
      title.dispose();
      data.dispose();
      resize.dispose();
      unsubs.forEach((u) => u());
      if (opened && !closed) api.shellClose(session.id, term).catch(() => {});
      xterm.dispose();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [term, session.id]);

  useEffect(() => {
    if (active) setTimeout(() => fitRef.current?.fit(), 0);
  }, [active]);

  useEffect(() => {
    if (focused && active) xtermRef.current?.focus();
  }, [focused, active]);

  const onContext = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const x = xtermRef.current;
    if (!x) return;
    // Shift+right-click, or "menu" mode, always shows the menu; otherwise copy a selection, or paste
    if (e.shiftKey || rcRef.current === "menu") return setMenu({ x: e.clientX, y: e.clientY });
    if (x.hasSelection()) void copySelection();
    else void pasteClipboard();
  };

  const toggleRc = () => {
    const next: RightClick = rc === "paste" ? "menu" : "paste";
    localStorage.setItem(RC_KEY, next);
    setRc(next);
    toast(next === "paste" ? "Right-click now copies a selection or pastes" : "Right-click now shows this menu");
  };

  const typeCmd = (c: string | null) => {
    if (!c) return toast("That is not a user name that can be typed safely.", "error");
    void send(`${c}\n`);
    xtermRef.current?.focus();
  };

  const items: ContextMenuItem[] = [
    { label: "Copy", hint: "Ctrl+Shift+C", disabled: !xtermRef.current?.hasSelection(), run: () => void copySelection() },
    { label: "Paste", hint: "Ctrl+V", run: () => void pasteClipboard() },
    { label: "Select all", run: () => xtermRef.current?.selectAll() },
    { label: "Clear screen", run: () => xtermRef.current?.clear() },
    { sep: true },
    !session.isRoot && { label: "Become root (sudo -i)", run: () => typeCmd(switchUserCommand("root", false)) },
    { label: "Switch user…", run: () => setPicking(true) },
    { sep: true },
    { label: rc === "paste" ? "Right-click: show this menu instead" : "Right-click: copy or paste instead", run: toggleRc },
  ];

  return (
    <div className="term-wrap">
      <div className="term-host" ref={host} onContextMenu={onContext} />
      {ask && <SudoPrompt serverId={session.id} user={ask} onFill={fillSudo} onDismiss={() => (setAsk(null), xtermRef.current?.focus())} />}
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={items}
          onClose={() => {
            setMenu(null);
            xtermRef.current?.focus();
          }}
        />
      )}
      {picking && (
        <Modal title="Switch user in this terminal" onClose={() => setPicking(false)}>
          <UserList
            serverId={session.id}
            maxHeight={280}
            onPick={(u) => {
              setPicking(false);
              typeCmd(switchUserCommand(u.name, session.isRoot));
            }}
          />
          <p className="muted small">
            {session.isRoot ? "Types su - and the user's name." : "Types sudo -iu and the user's name. If sudo asks for your password, a prompt offers to fill it in."}
          </p>
        </Modal>
      )}
    </div>
  );
}
