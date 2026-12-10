// Matching a repository check's findings to the rows of the repository list.
import type { JobFix, Repo } from "../types/manage.ts";

/** Identifies a fix inside one check result (the same fix can apply to several repositories). */
export const fixKey = (f: Pick<JobFix, "id" | "target">): string => `${f.id}|${f.target ?? ""}`;

const norm = (u: string) => u.trim().replace(/\/+$/, "").toLowerCase();

/** Whether the fix is about this repository: its address (apt) or its section name (dnf, yum). */
export function fixTouches(f: Pick<JobFix, "repos">, r: Pick<Repo, "uri" | "section">): boolean {
  return f.repos.some((k) => (r.section !== null && r.section === k) || r.uri.split(/\s+/).some((u) => u !== "" && norm(u) === norm(k)));
}

/** The fixes in a check result that concern one repository row. */
export const issuesFor = <F extends Pick<JobFix, "repos">>(fixes: F[], r: Pick<Repo, "uri" | "section">): F[] => fixes.filter((f) => fixTouches(f, r));

/** A short list of the repositories a fix is about, for the review list. */
export function affected(f: Pick<JobFix, "repos">): string {
  const host = (u: string) => (u.includes("://") ? u.split("://")[1].split("/")[0] : u);
  return [...new Set(f.repos.map(host))].join(", ");
}
