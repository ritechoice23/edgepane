// Crontab <-> structured items, and plain-English schedules.
// Unknown lines (comments, env vars) are kept verbatim so saving never destroys anything.

const OFF = "#edgepane-off: ";
const JOB = /^(@(?:reboot|yearly|annually|monthly|weekly|daily|midnight|hourly)|(?:\S+\s+){4}\S+)\s+(\S.*)$/;
const ENV = /^\s*[A-Za-z_]\w*\s*=/;

export function parseCron(text) {
  const items = [];
  for (const line of text.replace(/\r/g, "").split("\n")) {
    const t = line.trim();
    const off = t.startsWith(OFF);
    const body = off ? t.slice(OFF.length).trim() : t;
    const m = !body.startsWith("#") && !ENV.test(body) && JOB.exec(body);
    if (m) {
      const prev = items[items.length - 1];
      const before = items[items.length - 2];
      let note = "";
      const isNote = (x) => x?.type === "raw" && /^#\s?\S/.test(x.text) && !x.text.startsWith(OFF);
      if (isNote(prev) && !isNote(before)) {
        note = prev.text.replace(/^#\s?/, "");
        items.pop();
      }
      items.push({ type: "job", sched: m[1], cmd: m[2], off, note });
    } else {
      items.push({ type: "raw", text: line });
    }
  }
  while (items.length && items[items.length - 1].type === "raw" && items[items.length - 1].text === "") items.pop();
  return items;
}

export function serializeCron(items) {
  const out = [];
  for (const it of items) {
    if (it.type === "raw") out.push(it.text);
    else {
      if (it.note) out.push(`# ${it.note}`);
      out.push(`${it.off ? OFF : ""}${it.sched} ${it.cmd}`);
    }
  }
  return out.join("\n") + "\n";
}

const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAY_ABBR = { sun: 0, mon: 1, tue: 2, wed: 3, thu: 4, fri: 5, sat: 6 };
const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const pad = (n) => String(n).padStart(2, "0");
const num = (s) => (/^\d+$/.test(s) ? +s : null);

function dayName(tok) {
  const k = tok.toLowerCase().slice(0, 3);
  const n = k in DAY_ABBR ? DAY_ABBR[k] : num(tok);
  return n === null ? null : DAYS[n % 7];
}

export function describe(sched) {
  const special = {
    "@reboot": "At startup",
    "@hourly": "Every hour",
    "@daily": "Every day at 00:00",
    "@midnight": "Every day at 00:00",
    "@weekly": "Every Sunday at 00:00",
    "@monthly": "On the 1st of every month",
    "@yearly": "Every year on 1 January",
    "@annually": "Every year on 1 January",
  };
  if (special[sched]) return special[sched];
  const f = sched.split(/\s+/);
  if (f.length !== 5) return sched;
  const [mi, h, dom, mon, dow] = f;
  const step = (s) => /^\*\/(\d+)$/.exec(s)?.[1];
  const time = num(mi) !== null && num(h) !== null ? `${pad(h)}:${pad(mi)}` : null;
  const tail = [];

  let when;
  if (mi === "*" && h === "*") when = "Every minute";
  else if (step(mi) && h === "*") when = `Every ${step(mi)} minutes`;
  else if (num(mi) !== null && h === "*") when = `Every hour at :${pad(mi)}`;
  else if (num(mi) !== null && step(h)) when = `Every ${step(h)} hours at :${pad(mi)}`;
  else if (time) when = `At ${time}`;
  else return sched;

  if (dom !== "*") {
    if (step(dom)) tail.push(`every ${step(dom)} days`);
    else if (dom.split(",").every((d) => num(d) !== null)) tail.push(`on day ${dom.split(",").join(", ")}`);
    else return sched;
  }
  if (mon !== "*") {
    const names = mon.split(",").map((m) => (num(m) ? MONTHS[(+m - 1) % 12] : null));
    if (names.some((n) => !n)) return sched;
    tail.push(`in ${names.join(", ")}`);
  }
  if (dow !== "*") {
    if (dow === "1-5") tail.push("on weekdays");
    else if (dow === "0,6" || dow === "6,0") tail.push("on weekends");
    else {
      const names = dow.split(",").map(dayName);
      if (names.some((n) => !n)) return sched;
      tail.push(`on ${names.join(", ")}`);
    }
  }
  if (!tail.length && time) return `Every day at ${time}`;
  return [when, ...tail].join(" ");
}

export const DOW = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/** Build a schedule from the New-job form. */
export function buildSched({ kind, time = "02:00", dow = 1, dom = 1, custom = "" }) {
  const [h, m] = time.split(":").map((x) => +x || 0);
  switch (kind) {
    case "minute": return "* * * * *";
    case "5min": return "*/5 * * * *";
    case "15min": return "*/15 * * * *";
    case "hour": return `${m} * * * *`;
    case "day": return `${m} ${h} * * *`;
    case "week": return `${m} ${h} * * ${dow}`;
    case "month": return `${m} ${h} ${dom} * *`;
    case "reboot": return "@reboot";
    default: return custom.trim();
  }
}

export const validSched = (s) => /^@(reboot|yearly|annually|monthly|weekly|daily|midnight|hourly)$/.test(s) || /^(\S+\s+){4}\S+$/.test(s);
