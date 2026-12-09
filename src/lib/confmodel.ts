// Structured view of config files. The TEXT stays the single source of truth: we parse it into
// a small tree, and every edit is a function (text, node, ...) -> new text that touches only the
// bytes it must. Comments, blank lines and formatting survive, so the Form and Text views of the
// same file never disagree.
//
// Two shapes:
//   tree  — nginx and Apache: directives and nested blocks, with character offsets.
//   kv    — ini / "key = value" / "key value" files (php.ini, my.cnf, redis, sshd, systemd units).

import type { ConfStyle } from "../types/manage.ts";
import { TARGETS, globToRe } from "../views/settingsSchema.ts";
import type { Target } from "../views/settingsSchema.ts";

export type TreeSyntax = "nginx" | "apache";

/** A statement: [start, end) is the whole of it (nginx: through the ';', Apache: the logical line). */
export interface DirNode {
  kind: "dir";
  name: string;
  args: string[];
  raw: string;
  start: number;
  end: number;
}

/** A nested block: start..open is the header, bodyStart..close the body, [start, end) the whole block.
 *  The document root is a block too (`root: true`, name ""); its `open` is unused. */
export interface BlockNode {
  kind: "block";
  name: string;
  args: string[];
  raw: string;
  children: TreeNode[];
  start: number;
  end: number;
  open: number;
  bodyStart: number;
  close: number;
  root?: true;
}

export type TreeNode = DirNode | BlockNode;

/** Either a parsed tree or the reason the text could not be parsed. */
export type ParseResult = { root: BlockNode; syntax: TreeSyntax; error?: undefined } | { error: string; root?: undefined; syntax?: undefined };

/** One active setting in a key/value file. */
export interface KvEntry {
  section: string | null;
  key: string;
  value: string;
  line: number;
}

/** A run of lines belonging to one [section] (or Match scope); `name` undefined means "anywhere". */
interface Scope {
  name: string | null | undefined;
  from: number;
  to: number;
}

interface NamedScope extends Scope {
  name: string | null;
}

/** How a file is presented as a form: the tree view for web-server configs, or key/value fields. */
export type FormKind = { kind: "tree"; syntax: TreeSyntax } | { kind: "kv"; style: ConfStyle; target?: Target };

// ───────────────────────── shared text helpers ─────────────────────────

const lineStart = (t: string, i: number) => t.lastIndexOf("\n", i - 1) + 1;
const lineEnd = (t: string, i: number) => {
  const j = t.indexOf("\n", i);
  return j < 0 ? t.length : j;
};
const indentOf = (t: string, i: number) => t.slice(lineStart(t, i)).match(/^[ \t]*/)![0];

/** Quote a single argument only when it has to be. */
export const quoteArg = (v: string) => (/[\s;{}"'#<>]/.test(v) || v === "" ? `"${v.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"` : v);
export const joinArgs = (args: string[]) => args.map(quoteArg).join(" ");

// ───────────────────────── tree parsers ─────────────────────────
//
// node = { kind: "dir" | "block", name, args: string[], raw: string, children?: node[],
//          start, end, open?, bodyStart?, close? }
//   dir:   [start, end) is the whole statement (nginx: through the ';', Apache: the logical line)
//   block: start..open is the header, bodyStart..close the body, [start, end) the whole block

function nginxTokens(text: string): BlockNode {
  // Walks the text once, yielding statements. Throws on unbalanced input.
  const root: BlockNode = { kind: "block", name: "", args: [], raw: "", children: [], root: true, start: 0, end: text.length, open: 0, bodyStart: 0, close: text.length };
  const stack = [root];
  const n = text.length;
  let i = 0;
  let toks: { v: string; s: number; e: number }[] = [];
  const flush = () => (toks = []);

  while (i < n) {
    const c = text[i];
    if (c === "#") {
      while (i < n && text[i] !== "\n") i++;
      continue;
    }
    if (/\s/.test(c)) {
      i++;
      continue;
    }
    if (c === ";" || c === "{") {
      if (toks.length) {
        const name = toks[0].v;
        const rest = toks.slice(1);
        const args = rest.map((t) => t.v);
        const raw = rest.length ? text.slice(rest[0].s, rest[rest.length - 1].e) : "";
        const start = toks[0].s;
        const parent = stack[stack.length - 1];
        if (c === ";") {
          parent.children.push({ kind: "dir", name, args, raw, start, end: i + 1 });
        } else {
          // `end` and `close` are filled in when the matching "}" is reached (a block still open at the end is an error).
          const node: BlockNode = { kind: "block", name, args, raw, start, end: 0, open: i, bodyStart: i + 1, close: 0, children: [] };
          parent.children.push(node);
          stack.push(node);
        }
      } else if (c === "{") {
        throw new Error("Unexpected “{” with no name before it");
      }
      flush();
      i++;
      continue;
    }
    if (c === "}") {
      if (stack.length < 2) throw new Error("A “}” has no matching “{”");
      if (toks.length) throw new Error(`“${toks[0].v}” is missing its semicolon`);
      const b = stack.pop()!;
      b.close = i;
      b.end = i + 1;
      i++;
      continue;
    }
    // a word: quoted or bare
    const s = i;
    let v = "";
    if (c === '"' || c === "'") {
      i++;
      while (i < n && text[i] !== c) {
        if (text[i] === "\\" && i + 1 < n) {
          v += text[i + 1];
          i += 2;
        } else v += text[i++];
      }
      if (i >= n) throw new Error("A quote is never closed");
      i++;
    } else {
      while (i < n && !/[\s;{}]/.test(text[i]) && !(text[i] === "#" && i === s)) {
        if (text[i] === "$" && text[i + 1] === "{") {
          const j = text.indexOf("}", i);
          if (j < 0) throw new Error("A ${variable} is never closed");
          v += text.slice(i, j + 1);
          i = j + 1;
        } else v += text[i++];
      }
    }
    toks.push({ v, s, e: i });
  }
  if (toks.length) throw new Error(`“${toks[0].v}” is missing its semicolon`);
  if (stack.length > 1) throw new Error(`The “${stack[stack.length - 1].name}” block is never closed`);
  return root;
}

function apacheTokens(text: string): BlockNode {
  const root: BlockNode = { kind: "block", name: "", args: [], raw: "", children: [], root: true, start: 0, end: text.length, open: 0, bodyStart: 0, close: text.length };
  const stack = [root];
  const n = text.length;
  let pos = 0;
  while (pos <= n) {
    // one logical line (backslash continues onto the next physical line)
    let end = lineEnd(text, pos);
    while (end > pos && text[end - 1] === "\\" && end < n) end = lineEnd(text, end + 1);
    const full = text.slice(pos, end);
    const lead = full.match(/^\s*/)![0].length;
    const body = full.slice(lead).replace(/\s+$/, "");
    const s = pos + lead;
    const e = s + body.length;
    if (body && body[0] !== "#") {
      const flat = body.replace(/\\\r?\n\s*/g, " ");
      const parent = stack[stack.length - 1];
      let m: RegExpExecArray | null;
      if ((m = /^<\/\s*([A-Za-z0-9_]+)\s*>$/.exec(flat))) {
        if (stack.length < 2 || stack[stack.length - 1].name.toLowerCase() !== m[1].toLowerCase()) throw new Error(`“</${m[1]}>” does not match an open section`);
        const b = stack.pop()!;
        b.close = s;
        b.end = e;
      } else if ((m = /^<\s*([A-Za-z0-9_]+)\s*(.*?)\s*>$/.exec(flat))) {
        const node: BlockNode = { kind: "block", name: m[1], args: splitWords(m[2]), raw: m[2], start: s, end: 0, open: s, bodyStart: e, close: 0, children: [] };
        parent.children.push(node);
        stack.push(node);
      } else {
        const m2 = /^(\S+)\s*(.*)$/.exec(flat)!; // body is non-empty and starts with a non-space
        parent.children.push({ kind: "dir", name: m2[1], args: splitWords(m2[2]), raw: m2[2], start: s, end: e });
      }
    }
    if (end >= n) break;
    pos = end + 1;
  }
  if (stack.length > 1) throw new Error(`The <${stack[stack.length - 1].name}> section is never closed`);
  return root;
}

function splitWords(s: string) {
  const out: string[] = [];
  const re = /"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(s))) out.push((m[1] ?? m[2] ?? m[3]).replace(/\\(["'\\])/g, "$1"));
  return out;
}

/** Parse web-server config. Returns { root, syntax } or { error }. */
export function parseTree(text: string, syntax: TreeSyntax): ParseResult {
  try {
    const root = syntax === "apache" ? apacheTokens(text) : nginxTokens(text);
    return { root, syntax };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
}

// ───────────────────────── tree lookups ─────────────────────────

const same = (a: string, b: string, syntax: TreeSyntax) => (syntax === "apache" ? a.toLowerCase() === b.toLowerCase() : a === b);
export const dirs = (block: BlockNode, name: string, syntax: TreeSyntax) => block.children.filter((c): c is DirNode => c.kind === "dir" && same(c.name, name, syntax));
export const blocks = (block: BlockNode) => block.children.filter((c): c is BlockNode => c.kind === "block");

// ───────────────────────── tree edits ─────────────────────────

const dirLine = (syntax: TreeSyntax, name: string, raw: string) => (syntax === "nginx" ? `${name}${raw ? " " + raw : ""};` : `${name}${raw ? " " + raw : ""}`);

/** Where a new child should go, and with what indent. */
function slot(text: string, block: BlockNode, syntax: TreeSyntax, wantBlock: boolean) {
  const kids = block.children;
  let ref: TreeNode | null | undefined;
  if (wantBlock) ref = kids[kids.length - 1];
  else ref = [...kids].reverse().find((k) => k.kind === "dir") || null;
  const refEnd = ref ? ref.end : block.root ? 0 : syntax === "nginx" ? block.open + 1 : block.bodyStart;
  const indent = ref ? indentOf(text, ref.start) : block.root ? "" : indentOf(text, block.start) + "    ";
  const inline = !block.root && block.close !== undefined && lineEnd(text, refEnd) >= block.close;
  return { refEnd, indent, inline, first: !ref && block.root };
}

function insertLine(text: string, sl: ReturnType<typeof slot>, line: string) {
  if (sl.first) return line + "\n" + text;
  if (sl.inline) return text.slice(0, sl.refEnd) + " " + line + text.slice(sl.refEnd);
  const le = lineEnd(text, sl.refEnd);
  return text.slice(0, le) + "\n" + sl.indent + line + text.slice(le);
}

export function addDirective(text: string, block: BlockNode, syntax: TreeSyntax, name: string, raw: string) {
  return insertLine(text, slot(text, block, syntax, false), dirLine(syntax, name, raw));
}

export function setDirective(text: string, node: DirNode, syntax: TreeSyntax, raw: string) {
  return text.slice(0, node.start) + dirLine(syntax, node.name, raw) + text.slice(node.end);
}

export function setBlockArgs(text: string, node: BlockNode, syntax: TreeSyntax, raw: string) {
  if (syntax === "apache") return text.slice(0, node.start) + `<${node.name}${raw ? " " + raw : ""}>` + text.slice(node.bodyStart);
  return text.slice(0, node.start) + `${node.name}${raw ? " " + raw : ""} ` + text.slice(node.open);
}

/** Delete a directive or a whole block (and its own lines, if it had them to itself). */
export function removeNode(text: string, node: TreeNode) {
  const a = lineStart(text, node.start);
  const b = lineEnd(text, node.end);
  const aloneBefore = /^[ \t]*$/.test(text.slice(a, node.start));
  const aloneAfter = /^[ \t]*$/.test(text.slice(node.end, b));
  if (aloneBefore && aloneAfter) return text.slice(0, a) + text.slice(Math.min(b + 1, text.length));
  return text.slice(0, node.start) + text.slice(node.end);
}

export function removeNodes(text: string, nodes: TreeNode[]) {
  // last first, so earlier offsets stay valid
  return [...nodes].sort((x, y) => y.start - x.start).reduce((t, n) => removeNode(t, n), text);
}

/** Append a new block (with optional starter directives) at the end of `parent`. */
export function addBlock(text: string, parent: BlockNode, syntax: TreeSyntax, name: string, raw: string, body: [name: string, raw: string][] = []) {
  const sl = slot(text, parent, syntax, true);
  const ind = sl.first ? "" : sl.inline ? "" : sl.indent;
  const inner = body.map((d) => `${ind}    ${dirLine(syntax, d[0], d[1])}`);
  const lines =
    syntax === "apache"
      ? [`${ind}<${name}${raw ? " " + raw : ""}>`, ...inner, `${ind}</${name}>`]
      : [`${ind}${name}${raw ? " " + raw : ""} {`, ...inner, `${ind}}`];
  const hasKids = parent.children.length > 0;
  const chunk = (hasKids ? "\n" : "") + lines.join("\n");
  if (sl.first) return chunk.replace(/^\n/, "") + "\n" + text;
  const le = lineEnd(text, sl.refEnd);
  return text.slice(0, le) + "\n" + chunk.replace(/^\n/, hasKids ? "\n" : "") + text.slice(le);
}

// ───────────────────────── key / value files ─────────────────────────
//
// style: "ini" ([section] + key = value), "eq" (same, used by my.cnf / postgres / .env),
//        "space" (key value; sshd `Match` lines open a scope).

const esc = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const isComment = (l: string) => /^\s*[#;]/.test(l);
const header = (l: string, style: ConfStyle) => (style === "space" ? (/^\s*Match\s/i.test(l) ? l.trim() : null) : /^\s*\[([^\]]+)\]\s*$/.exec(l)?.[1] ?? null);
const entryRe = (style: ConfStyle) => (style === "space" ? /^(\s*)(\S+)(\s+)(.*?)\s*$/ : /^(\s*)([^\s=#;[][^=\s]*)(\s*=\s*)(.*?)\s*$/);

function scopes(lines: string[], style: ConfStyle) {
  const out: NamedScope[] = [{ name: null, from: 0, to: lines.length }];
  lines.forEach((l, i) => {
    const h = header(l, style);
    if (h !== null) {
      out[out.length - 1].to = i;
      out.push({ name: h, from: i + 1, to: lines.length });
    }
  });
  return out;
}

const kvSplit = (t: string) => t.split("\n");
const sameKey = (a: string, b: string, style: ConfStyle) => (style === "space" ? a.toLowerCase() === b.toLowerCase() : a === b);

/** Every active setting: [{section, key, value, line}] */
export function listKv(text: string, style: ConfStyle): KvEntry[] {
  const lines = kvSplit(text);
  const re = entryRe(style);
  const out: KvEntry[] = [];
  for (const sc of scopes(lines, style)) {
    for (let i = sc.from; i < sc.to; i++) {
      if (isComment(lines[i]) || !lines[i].trim()) continue;
      const m = re.exec(lines[i]);
      if (m) out.push({ section: sc.name, key: m[2], value: m[4], line: i });
    }
  }
  return out;
}

/**
 * Which lines a setting lives in.
 *   section = "name"   that [section]
 *   section = null     lines before the first header
 *   section = undefined  anywhere (php.ini keys sit under [PHP]); for `space` files, the global part
 *                        before any `Match` line, so edits never land inside a Match block
 */
function pick(lines: string[], style: ConfStyle, section: string | null | undefined): Scope | null {
  const all = scopes(lines, style);
  if (section === undefined) return style === "space" ? all[0] : { name: undefined, from: 0, to: lines.length };
  return all.find((s) => s.name === section) || null;
}

export function getKv(text: string, style: ConfStyle, section: string | null | undefined, key: string): string | undefined {
  const lines = kvSplit(text);
  const sc = pick(lines, style, section);
  if (!sc) return undefined;
  const re = entryRe(style);
  let v: string | undefined; // the last assignment wins
  for (let i = sc.from; i < sc.to; i++) {
    if (isComment(lines[i]) || !lines[i].trim()) continue;
    const m = re.exec(lines[i]);
    if (m && sameKey(m[2], key, style)) v = m[4];
  }
  return v;
}

export function setKv(text: string, style: ConfStyle, section: string | null | undefined, key: string, value: string) {
  const lines = kvSplit(text);
  const re = entryRe(style);
  const sc = pick(lines, style, section);
  const make = (indent: string, sep: string) => `${indent}${key}${sep}${value}`;
  const defSep = style === "space" ? " " : " = ";

  if (!sc) {
    if (typeof section !== "string") return text;
    while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
    lines.push("", `[${section}]`, make("", defSep), "");
    return lines.join("\n");
  }
  let active = -1;
  for (let i = sc.from; i < sc.to; i++) {
    if (isComment(lines[i])) continue;
    const m = re.exec(lines[i]);
    if (m && sameKey(m[2], key, style)) active = i;
  }
  if (active >= 0) {
    const m = re.exec(lines[active])!; // `active` is a line that matched above
    lines[active] = make(m[1], m[3]);
    return lines.join("\n");
  }
  let example = -1;
  const exRe = new RegExp(`^\\s*[#;]+\\s*${esc(key)}\\s*(=|\\s|$)`, style === "space" ? "i" : "");
  for (let i = sc.from; i < sc.to; i++) if (exRe.test(lines[i])) example = i;
  if (example >= 0) {
    lines.splice(example + 1, 0, make(lines[example].match(/^\s*/)![0], defSep));
    return lines.join("\n");
  }
  // A brand-new key with no section given goes with the file's main settings (php.ini's [PHP]),
  // not at the very end under whatever the last section happens to be.
  let ins = sc;
  if (section === undefined && style !== "space") {
    const all = scopes(lines, style);
    const used = (s: Scope) => lines.slice(s.from, s.to).some((l) => l.trim() && !isComment(l) && re.test(l));
    ins = all.find((s) => s.name === null && used(s)) || all.find((s) => s.name !== null) || all[0];
  }
  let at = ins.to;
  while (at > ins.from && !lines[at - 1].trim()) at--;
  lines.splice(at, 0, make("", defSep));
  return lines.join("\n");
}

export function removeKv(text: string, style: ConfStyle, section: string | null | undefined, key: string) {
  const lines = kvSplit(text);
  const re = entryRe(style);
  const sc = pick(lines, style, section);
  if (!sc) return text;
  const drop = new Set<number>();
  for (let i = sc.from; i < sc.to; i++) {
    if (isComment(lines[i])) continue;
    const m = re.exec(lines[i]);
    if (m && sameKey(m[2], key, style)) drop.add(i);
  }
  return lines.filter((_, i) => !drop.has(i)).join("\n");
}

// ───────────────────────── which form fits a file ─────────────────────────

const KV_EXT: Record<string, ConfStyle> = { ini: "ini", cnf: "ini", service: "ini", timer: "ini", socket: "ini", env: "eq" };

/**
 * Decide how to present a file as a form.
 * Returns null (text only) or { kind: "tree", syntax } | { kind: "kv", style, target? }.
 */
export function detectForm(path: string, text: string): FormKind | null {
  const base = path.split("/").pop()!;
  const ext = base.includes(".") ? base.split(".").pop()!.toLowerCase() : "";

  // nginx first: nginx.conf is also a Server Settings target, but the tree form is richer.
  if (/^\/etc\/nginx\//.test(path) || /^\/usr\/local\/(etc\/)?nginx\//.test(path)) return { kind: "tree", syntax: "nginx" };
  if (/^\/etc\/(apache2|httpd)\//.test(path)) return { kind: "tree", syntax: "apache" };

  for (const t of TARGETS) {
    if (t.id !== "nginx" && t.paths.some((g) => globToRe(g).test(path))) return { kind: "kv", style: t.style, target: t };
  }

  if (ext === "conf" || ext === "") {
    if (/^\s*<VirtualHost\b/im.test(text)) return { kind: "tree", syntax: "apache" };
    if (/^\s*(server|upstream|location\b[^\n]*)\s*\{/m.test(text) && /;\s*$/m.test(text)) return { kind: "tree", syntax: "nginx" };
  }
  if (base === ".env" || base.startsWith(".env.")) return { kind: "kv", style: "eq" };
  if (KV_EXT[ext]) return { kind: "kv", style: KV_EXT[ext] };
  return null;
}
