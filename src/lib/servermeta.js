// What we last learned about each saved server (its operating system and address), so a server that is not
// connected still shows what it is. Cached in local storage and mirrored into servers.json in the data folder (so it
// follows the folder to another computer); no credentials, nothing about its health.
import { api } from "../api.js";

const KEY = "edgepane.servermeta";
const read = () => {
  try {
    return JSON.parse(localStorage.getItem(KEY) || "{}");
  } catch {
    return {};
  }
};

export const getMeta = (profileId) => read()[profileId] || null;

export function saveMeta(profileId, info) {
  if (!profileId || !info?.os) return;
  const all = read();
  const next = { os: info.os, ip: info.ip || "", host: info.host || "", seen: Date.now() };
  const old = all[profileId];
  if (old && old.os === next.os && old.ip === next.ip && Date.now() - old.seen < 3600_000) return;
  all[profileId] = next;
  localStorage.setItem(KEY, JSON.stringify(all));
  api.profileMeta(profileId, next).catch(() => {});
}

/** Fill the local cache from servers.json for servers this computer has not seen yet. */
export function seedMeta(profiles = []) {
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

export const forgetMeta = (profileId) => {
  const all = read();
  delete all[profileId];
  localStorage.setItem(KEY, JSON.stringify(all));
};

/** Brand tile id for an operating system name. */
export const osBrand = (os = "") => (/ubuntu/i.test(os) ? "ubuntu" : "linux");
