// What we last learned about each saved server (its operating system and address), so a server that is not
// connected still shows what it is. Cached in local storage and mirrored into servers.json in the data folder (so it
// follows the folder to another computer); no credentials, nothing about its health.
import { api } from "../api.ts";
import type { Profile, ProfileMeta } from "../types/core.ts";

const KEY = "edgepane.servermeta";
const read = (): Record<string, ProfileMeta> => {
  try {
    return JSON.parse(localStorage.getItem(KEY) || "{}");
  } catch {
    return {};
  }
};

export const getMeta = (profileId: string): ProfileMeta | null => read()[profileId] || null;

export function saveMeta(profileId: string | null | undefined, info: Partial<Pick<ProfileMeta, "os" | "ip" | "host">> | null | undefined) {
  if (!profileId || !info?.os) return;
  const all = read();
  const next: ProfileMeta = { os: info.os, ip: info.ip || "", host: info.host || "", seen: Date.now() };
  const old = all[profileId];
  if (old && old.os === next.os && old.ip === next.ip && Date.now() - old.seen < 3600_000) return;
  all[profileId] = next;
  localStorage.setItem(KEY, JSON.stringify(all));
  api.profileMeta(profileId, next).catch(() => {});
}

/** Fill the local cache from servers.json for servers this computer has not seen yet. */
export function seedMeta(profiles: Profile[] = []) {
  const all = read();
  let changed = false;
  for (const p of profiles) {
    if (p.meta?.os && !all[p.id]) {
      all[p.id] = p.meta;
      changed = true;
    }
  }
  if (changed) localStorage.setItem(KEY, JSON.stringify(all));
}

export const forgetMeta = (profileId: string) => {
  const all = read();
  delete all[profileId];
  localStorage.setItem(KEY, JSON.stringify(all));
};

/** Brand tile id for an operating system name. */
export const osBrand = (os = ""): "ubuntu" | "linux" => (/ubuntu/i.test(os) ? "ubuntu" : "linux");
