import assert from "node:assert/strict";
import { describe, explainedBy, review, severity, summarizePackages } from "./activity.ts";
import type { AuditRef, ReviewedChange } from "./activity.ts";
import type { Change, ChangeKind } from "./types/security.ts";

const c = (section: string, change: ChangeKind, key: string, before: string | null = null, after: string | null = null): Change => ({ section, change, key, before, after });
assert.equal(describe(c("pkg", "changed", "nginx", "1.0", "1.1")), "Updated nginx: 1.0 → 1.1");
assert.equal(describe(c("user", "added", "mallory")), "New user mallory");
assert.equal(describe(c("port", "added", "tcp/0.0.0.0:80", null, 'users:(("nginx",pid=1,fd=6))')), "Now listening on tcp/0.0.0.0:80 (nginx)");
assert.equal(describe(c("sys", "changed", "boot", "a", "b")), "The server was rebooted");

assert.equal(severity(c("user", "added", "mallory")), "high");
assert.equal(severity(c("file", "changed", "/etc/ssh/sshd_config")), "high");
assert.equal(severity(c("port", "added", "tcp/127.0.0.1:6379")), "normal");
assert.equal(severity(c("port", "added", "tcp/0.0.0.0:6379")), "high");
assert.equal(severity(c("pkg", "added", "curl")), "low");

const audits: AuditRef[] = [{ category: "users", ok: true, source: "ui" }, { category: "services", ok: false, source: "ui" }, { category: "firewall", ok: true, source: "system" }];
assert.equal(explainedBy(c("user", "added", "amy"), audits).length, 1);
assert.equal(explainedBy(c("run", "added", "x"), audits).length, 0); // failed + wrong source never explain
assert.equal(explainedBy(c("fw", "added", "r"), audits).length, 0);

// unexplained high-severity changes sort first
const r = review([c("pkg", "added", "a"), c("user", "added", "amy"), c("user", "added", "eve")], [{ category: "users", ok: true, source: "ui" }]);
assert.equal(r[0].severity, "high");
const many = Array.from({ length: 8 }, (_, i): ReviewedChange<AuditRef> => ({ ...c("pkg", "added", `p${i}`), severity: "low", via: [] }));
const s = summarizePackages([...many, { ...c("user", "added", "z"), severity: "high" as const, via: [] }]);
assert.equal(s.length, 2);
assert.equal(s.find((x) => x.change === "summary")!.items!.length, 8);
console.log("activity ok");
