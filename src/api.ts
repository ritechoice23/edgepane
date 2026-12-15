import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { AUDITED, auditEntry } from "./audit.ts";
import { coreCommands } from "./commands/core.ts";
import { dbCommands } from "./commands/db.ts";
import { manageCommands } from "./commands/manage.ts";
import { deployCommands } from "./commands/deploy.ts";
import { gitCommands } from "./commands/git.ts";
import { opsCommands } from "./commands/ops.ts";
import { securityCommands } from "./commands/security.ts";
import type { Session } from "./types/core.ts";

export { listen, open, save };

// Thin typed wrappers so views never build command names by hand. Each area lives in src/commands/.
const { auditAppend: auditAppendRaw, ...raw } = {
  ...coreCommands,
  ...manageCommands,
  ...securityCommands,
  ...dbCommands,
  ...opsCommands,
  ...deployCommands,
  ...gitCommands,
};

type Raw = typeof raw;
type CommandName = keyof Raw;
type AnyCall = (...args: unknown[]) => Promise<unknown>;

const auditAppend = (id: string, entry: Parameters<typeof auditAppendRaw>[1]) => auditAppendRaw(id, entry).catch(() => {});

// Every call that changes a server is recorded (what, where, ok or failed) without its secrets; see audit.ts.
const audited = Object.fromEntries(
  Object.entries(raw).map(([name, fn]) => {
    const call = fn as AnyCall;
    if (!Object.hasOwn(AUDITED, name)) return [name, call];
    const wrapped: AnyCall = async (...args) => {
      const id = String(args[0]);
      try {
        const r = await call(...args);
        const e = auditEntry(name, args, true);
        if (e) void auditAppend(id, e);
        return r;
      } catch (err) {
        const e = auditEntry(name, args, false, errText(err));
        if (e) void auditAppend(id, e);
        throw err;
      }
    };
    return [name, wrapped];
  })
) as Record<string, AnyCall>;


// ---- Prefetch cache -------------------------------------------------------
// Right after a server connects we quietly run the read-only calls every app
// makes when it opens. A prefetched answer is handed over exactly once to the
// first matching call, so windows open with data already there; every later
// call (refresh buttons, polling) still goes to the server live. Anything that
// changes a server throws that server's prefetched answers away.
const TTL = 90_000;
interface Slot {
  p: Promise<unknown>;
  at: number;
  gen: number;
}
const slots = new Map<string, Slot>(); // "id|name|args" -> prefetched call
const gens = new Map<string, number>(); // server id -> bump counter, voids in-flight prefetches
const PREFETCHED = new Set(["sitesList", "servicesList", "usersList", "namesList", "cronInfo", "fwStatus", "overview", "systemInfo", "appsCatalog", "certsScan", "listDir", "dbDetect", "reposList", "updatesCheck"]);
const KEEPS = /^(deploy(Status|EnvGet|Log)|siteInspect|siteNeeds|siteAddress|git(SigninInfo|Accounts|DeviceStart|DevicePoll|Repos|Branches|Detect|RepoFromUrl)|readText|snapshot|serviceLogs|download|httpsPreflight|db|shell|logs|audit|history|snap|alerts|vault|prefs|data|agent|profile|fp|find|changes|login|path(Info|sExist)|conf(Read|Live)|cron(Read|Logs|Info)|ssh(KeysRead))/;
const slotKey = (name: string, args: unknown[]) => `${args[0]}|${name}|${JSON.stringify(args)}`;

function warm(name: string, args: unknown[]) {
  const id = String(args[0]);
  const gen = gens.get(id) || 0;
  const key = slotKey(name, args);
  const p = audited[name](...args);
  p.catch(() => slots.get(key)?.p === p && slots.delete(key));
  slots.set(key, { p, at: Date.now(), gen });
}

function take(name: string, args: unknown[]): Promise<unknown> | null {
  const key = slotKey(name, args);
  const slot = slots.get(key);
  if (!slot) return null;
  slots.delete(key);
  if (Date.now() - slot.at > TTL || slot.gen !== (gens.get(String(args[0])) || 0)) return null;
  // Having served this open, line up the next one in the background.
  setTimeout(() => warm(name, args), 0);
  return slot.p;
}

function invalidate(id: string) {
  gens.set(id, (gens.get(id) || 0) + 1);
  for (const k of [...slots.keys()]) if (k.startsWith(`${id}|`)) slots.delete(k);
}

export const api = Object.fromEntries(
  Object.entries(audited).map(([name, fn]) => {
    const wrapped: AnyCall = PREFETCHED.has(name)
      ? (...args) => {
          const hit = take(name, args);
          // A failed prefetch falls back to a normal live call.
          return hit ? hit.catch(() => fn(...args)) : fn(...args);
        }
      : (...args) => {
          if (typeof args[0] === "string" && !KEEPS.test(name)) invalidate(args[0]);
          return fn(...args);
        };
    return [name, wrapped];
  })
) as unknown as Raw;

// Warm the first-open data for one server, one call at a time so it never
// competes with what the user is doing.
export function prefetchServer(session: Pick<Session, "id" | "home" | "isRoot">): () => void {
  const id = session.id;
  const plan: [CommandName, unknown[]][] = [
    ["overview", [id]], ["servicesList", [id]], ["sitesList", [id]], ["listDir", [id, session.home, !!session.isRoot]],
    ["systemInfo", [id]], ["usersList", [id]], ["fwStatus", [id]], ["certsScan", [id]], ["cronInfo", [id]],
    ["namesList", [id]], ["appsCatalog", [id]], ["dbDetect", [id]], ["reposList", [id]], ["updatesCheck", [id]],
  ];
  let stopped = false;
  (async () => {
    for (const [name, args] of plan) {
      if (stopped) return;
      warm(name, args);
      await slots.get(slotKey(name, args))?.p.catch(() => {});
    }
  })();
  return () => {
    stopped = true;
  };
}

export const errText = (e: unknown): string => {
  if (typeof e === "string") return e;
  if (e instanceof Error && e.message) return e.message;
  if (typeof e === "object" && e !== null && "message" in e && typeof e.message === "string" && e.message) return e.message;
  return JSON.stringify(e);
};
export const uid = (): string => crypto.randomUUID();
