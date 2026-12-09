import type { ConnState } from "../types/core.ts";

/** A problem with a jump host (bastion) on the way to a server, as reported by the backend. */
export type JumpIssue =
  | { kind: "unknown"; fp: string; host: string; port: number }
  | { kind: "mismatch"; expected: string; got: string; host: string }
  | { kind: "nosecret"; name: string };

/** "host:2200" or "[::1]:22" -> host and port. */
function hostPort(s: string): { host: string; port: number } {
  const at = s.lastIndexOf(":");
  const port = Number(s.slice(at + 1));
  return at > 0 && Number.isInteger(port) && port > 0 ? { host: s.slice(0, at), port } : { host: s, port: 22 };
}

/** Recognise the jump-host error codes (`JUMP_HOSTKEY_UNKNOWN|fp|host:port`, ...); null for any other message. */
export function parseJumpError(msg: string): JumpIssue | null {
  const p = msg.split("|");
  if (p[0] === "JUMP_HOSTKEY_UNKNOWN" && p.length >= 3) return { kind: "unknown", fp: p[1], ...hostPort(p.slice(2).join("|")) };
  if (p[0] === "JUMP_HOSTKEY_MISMATCH" && p.length >= 4) return { kind: "mismatch", expected: p[1], got: p[2], host: p.slice(3).join("|") };
  if (p[0] === "JUMP_NO_SECRET" && p.length >= 2) return { kind: "nosecret", name: p.slice(1).join("|") };
  return null;
}

/** What to tell the person about an issue that cannot be fixed with a single "trust" click. */
export function jumpMessage(i: JumpIssue): string {
  if (i.kind === "mismatch") {
    return `The host key of the jump server ${i.host} CHANGED (expected ${i.expected}, got ${i.got}). This could be a man-in-the-middle attack, or the server was reinstalled. Do not continue unless you know why. If it was reinstalled, remove it from known_hosts.json in the data folder and connect again.`;
  }
  if (i.kind === "nosecret") {
    return `The jump server “${i.name}” has no saved login. Connect to it once with “Save the login” ticked, or set it to sign in with your SSH agent, then try again.`;
  }
  return `The jump server ${i.host} is not trusted yet.`;
}

/** One line for the toast that follows a connection's recovery (`conn-state` events). */
export function connStateText(c: ConnState): string {
  if (c.state === "reconnecting") return `Lost the connection to ${c.label}. Reconnecting…`;
  if (c.state === "connected") return `Reconnected to ${c.label}.`;
  return `Could not reconnect to ${c.label}${c.error ? `: ${c.error}` : "."} Close it and sign in again.`;
}
