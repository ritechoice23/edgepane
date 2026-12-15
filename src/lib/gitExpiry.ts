import type { GitAccount } from "../types/git.ts";

/** How many days before a sign-in lapses the person is told to sign in again. */
export const RENEW_WARN_DAYS = 14;

export type Renewal =
  /** GitHub never expires this sign-in (the EdgePane app's tokens do not, today), so there is nothing to renew */
  | { state: "never" }
  | { state: "ok" | "soon" | "past"; at: number; days: number };

/**
 * When the person has to sign in again. A sign-in with a saved renewal token is renewed by EdgePane until that
 * token runs out; one without (a pasted token, or no renewal token) lapses with the token itself.
 */
export function renewal(a: Pick<GitAccount, "expiresAt" | "refreshExpiresAt">, nowSec = Date.now() / 1000): Renewal {
  const at = a.refreshExpiresAt ?? a.expiresAt;
  if (at == null) return { state: "never" };
  const days = Math.ceil((at - nowSec) / 86400);
  return { state: at <= nowSec ? "past" : days <= RENEW_WARN_DAYS ? "soon" : "ok", at, days };
}

const longDate = (at: number) => new Date(at * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });

/** The warning for the list, or "" when there is nothing to say yet. */
export function renewalLabel(r: Renewal, format: (at: number) => string = longDate): string {
  if (r.state === "past") return `Sign-in expired on ${format(r.at)}`;
  if (r.state === "soon") return `Sign in again by ${format(r.at)} (${r.days} ${r.days === 1 ? "day" : "days"} left)`;
  return "";
}
