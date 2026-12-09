// Pure helpers for the Users app.
import type { UserRow } from "../types/security.ts";

/** A key line from authorized_keys, with the index of its line. */
export interface ParsedKey {
  line: number;
  type: string;
  key: string;
  comment: string;
  options: string;
}

export interface UserStatus {
  tone: "" | "ok" | "bad";
  label: string;
  disabled: boolean;
  /** plain-language password state */
  password: string;
  warn?: string;
}

export const validUsername = (s: string) => /^[a-z_][a-z0-9_-]{0,31}$/.test(s);

export const initials = (name: string) => (name.replace(/[^a-z0-9]/gi, "").slice(0, 2) || "?").toUpperCase();

/** Stable hue (0-359) from a name, so each user keeps their colour. */
export function hue(name: string) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) % 360;
  return h;
}

const KEY_RE = /^(ssh-(ed25519|rsa|dss)|ecdsa-sha2-nistp(256|384|521)|sk-ssh-ed25519@openssh\.com|sk-ecdsa-sha2-nistp256@openssh\.com)$/;

/** authorized_keys lines that hold a key (options before the key type are allowed). */
export function keyLines(text: string) {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"))
    .filter((l) => l.split(/\s+/).some((t, i, a) => KEY_RE.test(t) && a[i + 1] && /^[A-Za-z0-9+/=]+$/.test(a[i + 1])));
}

/** Parsed keys with the index of their line, so one can be removed without touching the rest. */
export function parseKeys(text: string): ParsedKey[] {
  const out: ParsedKey[] = [];
  text.split("\n").forEach((raw, line) => {
    const l = raw.trim();
    if (!l || l.startsWith("#")) return;
    const t = l.split(/\s+/);
    const i = t.findIndex((x) => KEY_RE.test(x));
    if (i < 0) return;
    out.push({ line, type: t[i], key: t[i + 1] || "", comment: t.slice(i + 2).join(" "), options: t.slice(0, i).join(" ") });
  });
  return out;
}

const ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789-_";
export function generatePassword(len = 18) {
  const buf = new Uint32Array(len);
  crypto.getRandomValues(buf);
  return Array.from(buf, (n) => ALPHABET[n % ALPHABET.length]).join("");
}

/** One plain-language summary of an account's sign-in state. */
export function userStatus(u: Pick<UserRow, "expired" | "state" | "canLogin" | "admin">): UserStatus {
  const disabled = u.expired || u.state === "locked";
  const password =
    u.state === "empty" ? "No password set (anyone can sign in)" : u.state === "pass" || u.state === "locked" ? "Has a password" : u.state === "none" ? "No password (keys only)" : "Password state unknown";
  if (u.state === "empty") return { tone: "bad", label: "No password", disabled: false, password, warn: "This account has an empty password, so anyone who can reach the server can sign in as it. Set a password or disable the account." };
  if (u.expired) return { tone: "bad", label: "Disabled", disabled: true, password };
  if (u.state === "locked") return { tone: "bad", label: "Locked", disabled, password };
  if (!u.canLogin) return { tone: "", label: "Service account", disabled: false, password };
  return { tone: "ok", label: u.admin ? "Administrator" : "Active", disabled: false, password };
}
