import assert from "node:assert";
import type { CronJob, CronRaw } from "./cron.ts";
import { parseCron, serializeCron, describe, buildSched, validSched } from "./cron.ts";

const text = "# Edit this file\n# m h dom mon dow command\nMAILTO=me@x.com\n# Nightly backup\n30 2 * * * /usr/local/bin/backup.sh\n#edgepane-off: */5 * * * * /bin/ping\n@reboot /opt/start.sh\n";
const items = parseCron(text);
assert.equal(items.filter((i) => i.type === "job").length, 3);
const j = items.filter((i): i is CronJob => i.type === "job");
assert.equal(j[0].note, "Nightly backup");
assert.equal(j[0].cmd, "/usr/local/bin/backup.sh");
assert.ok(j[1].off && j[1].sched === "*/5 * * * *");
assert.equal(items.find((i): i is CronRaw => i.type === "raw" && i.text.startsWith("MAILTO"))!.text, "MAILTO=me@x.com");
assert.equal(serializeCron(items), text, "round trip is lossless");
assert.equal(parseCron("# a\n# b\n0 1 * * * x").find((i): i is CronJob => i.type === "job")!.note, "", "multi-line comments are not notes");

assert.equal(describe("* * * * *"), "Every minute");
assert.equal(describe("*/10 * * * *"), "Every 10 minutes");
assert.equal(describe("15 * * * *"), "Every hour at :15");
assert.equal(describe("30 2 * * *"), "Every day at 02:30");
assert.equal(describe("0 9 * * 1-5"), "At 09:00 on weekdays");
assert.equal(describe("0 4 * * 1"), "At 04:00 on Monday");
assert.equal(describe("0 0 1 * *"), "At 00:00 on day 1");
assert.equal(describe("0 3 * * mon,fri"), "At 03:00 on Monday, Friday");
assert.equal(describe("@reboot"), "At startup");
assert.equal(describe("1-5 * * * *"), "1-5 * * * *");
assert.equal(buildSched({ kind: "week", time: "04:05", dow: 3 }), "5 4 * * 3");
assert.ok(validSched("*/5 * * * *") && validSched("@daily") && !validSched("* * *"));
console.log("cron ok");
