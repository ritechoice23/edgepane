// Values the screen has loaded from the server's environment file, by scope (a site). They are masked wherever they
// appear in output, even without a name in front of them. Kept apart from the Environment form, which forgets its
// rows when the tab is left.
const known = new Map<string, string[]>();

/** Remember environment values to mask in output. Only values of 6 or more characters are kept. */
export function registerSecrets(scope: string, values: string[]) {
  const keep = [...new Set(values.filter(v => v.length >= 6))];
  if (keep.length) known.set(scope, keep);
  else known.delete(scope);
}

export function clearSecrets(scope: string) {
  known.delete(scope);
}

/** The words that make a name a secret: DB_PASS, APP_KEY, STRIPE_KEY, AWS_ACCESS_KEY_ID, "password", clientSecret... */
const NAME = String.raw`[\w.-]*(?:keys?|pass(?:word|wd|phrase)?|pwd|credentials?|auth|authorization|secrets?|tokens?|database_url|private_key|dsn)(?:[_.-]?(?:id|value|string|b64|base64))?`;
const NAMED_VALUE = new RegExp(String.raw`(\b${NAME})(["']?)([ \t]*[=:][ \t]*)("(?:[^"\\\r\n]|\\.)*"|'[^'\r\n]*'|[^\r\n]*)`, "gi");
/** Prefixes of tokens that identify themselves, with enough characters after them to be a real one. */
const TOKEN = /\b(?:(?:gh[pousr]_|github_pat_|glpat-|npm_|xox[abprs]-|(?:sk|rk)_(?:live|test)_|whsec_|sk-ant-|sk-proj-)[\w-]{6,}|AKIA[0-9A-Z]{16}|eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]*)/g;

/**
 * Defence in depth for common credentials in tool output. Keep matching line-local.
 * `extra` are values to mask wherever they appear, on top of the ones registered with registerSecrets.
 */
export function redactOutput(text: string, extra: string[] = []): string {
  const literal = [...new Set([...extra, ...[...known.values()].flat()].filter(v => v.length >= 6))].sort((a, b) => b.length - a.length);
  let out = text.replace(/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)/g, "[private key hidden]");
  for (const value of literal) if (out.includes(value)) out = out.split(value).join("[hidden]");
  return out
    // a password or token inside an address: any user at all for http(s), user:password@ for every other scheme
    .replace(/\b(https?:\/\/)[^/\s@]+@/gi, "$1[hidden]@")
    .replace(/\b([a-z][a-z0-9+.-]*:\/\/)[^/\s@]*:[^/\s@]*@/gi, "$1[hidden]@")
    .replace(/\bBearer[ \t]+[\w.~+/=-]{8,}/gi, "Bearer [hidden]")
    .replace(TOKEN, "[token hidden]")
    .replace(/(\b(?:authorization|proxy-authorization|cookie|set-cookie)\s*:[ \t]*)[^\r\n]*/gi, "$1[hidden]")
    .replace(NAMED_VALUE, (_all, name: string, quote: string, sep: string, value: string) => {
      if (value.startsWith('"') || value.startsWith("'")) return name + quote + sep + value[0] + "[hidden]" + value[0];
      // JSON-style ("token": 123, ...): the value ends at the next separator. Otherwise it runs to the end of the line.
      return name + quote + sep + "[hidden]" + (quote ? value.replace(/^[^,}\]]*/, "") : "");
    });
}

/** A task that prints nothing for this long is offered "Abandon view": the end-of-task message may never come. */
export const STUCK_AFTER_MIN = 10;

/** The shape of a task the screen is following, as far as these checks need it. */
interface Followed {
  done: boolean;
  code?: number;
  startedAt?: number;
  activeAt?: number;
  notStarted?: boolean;
}

/** Whether a running task has been silent for `minutes` or more (milliseconds since epoch for `now`). */
export function isStuck(job: Followed, now: number, minutes = STUCK_AFTER_MIN): boolean {
  if (job.done) return false;
  const since = job.activeAt ?? job.startedAt;
  return since !== undefined && now - since >= minutes * 60_000;
}

/** The connection dropped while the task ran (no exit status, or ssh's own 255): the server may still be working. */
export const lostConnection = (job: Followed): boolean => job.done && !job.notStarted && (job.code === 255 || job.code === -1);

export const CONNECTION_LOST = "Connection lost. The server may still be running this: check History before running it again.";
export const ABANDONED = "Stopped watching this task. The server may still be running it: check History before running it again.";

const stageHeader = /^==> ([a-z_]+)(?:\s|$)/;
export function outputStages(text: string) {
  return [...new Set(text.split("\n").map(line => stageHeader.exec(line)?.[1]).filter((s): s is string => !!s))];
}

export function filterOutput(text: string, query: string, issues: boolean, stage = "") {
  const search = query.trim().toLowerCase();
  if (!search && !issues && !stage) return text;
  if (stage) {
    let selected = false;
    text = text.split("\n").filter(line => {
      const tag = stageHeader.exec(line);
      if (tag) selected = tag[1] === stage;
      const keep = selected;
      if (line.startsWith("Stage " + stage + " finished in ")) selected = false;
      return keep;
    }).join("\n");
  }
  return text.split("\n").filter(line =>
    (!issues || /error|fail|warn|denied|fatal|exception|timeout/i.test(line)) &&
    (!search || line.toLowerCase().includes(search))
  ).join("\n");
}
