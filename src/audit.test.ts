import assert from "node:assert/strict";
import { AUDITED, auditEntry } from "./audit.ts";
import type { AuditIn } from "./types/core.ts";

let e: AuditIn | null = auditEntry("serviceAction", ["c1", "nginx.service", "restart"], true);
assert.deepEqual(e, { source: "ui", category: "services", action: "Restart nginx", target: "nginx.service", ok: true, detail: "" });

// secrets never reach the log
e = auditEntry("userPassword", ["c1", "bob", "hunter2-secret", true], true);
assert.equal(JSON.stringify(e).includes("hunter2"), false);
assert.equal(e!.target, "bob");
e = auditEntry("userCreate", ["c1", { name: "amy", password: "p4ss-word", groups: [] }], true);
assert.equal(JSON.stringify(e).includes("p4ss"), false);
e = auditEntry("writeText", ["c1", "/etc/x", "PASSWORD=abc", true], true);
assert.equal(JSON.stringify(e).includes("abc"), false);
assert.equal(e!.detail, "12 characters");
e = auditEntry("sshKeysWrite", ["c1", "bob", "ssh-ed25519 AAAAsecretkey bob@x\nssh-rsa BBB c"], true);
assert.equal(e!.detail, "2 key(s)");

// failures record why
e = auditEntry("deletePath", ["c1", "/srv/a"], false, "Permission denied\nmore");
assert.equal(e!.ok, false);
assert.equal(e!.detail, "Failed: Permission denied");

// read-only calls are not recorded; the terminal is tagged
assert.equal(auditEntry("listDir", ["c1", "/"], true), null);
assert.equal(auditEntry("shellOpen", ["c1", "t1"], true)!.source, "terminal");

// every spec returns an array without throwing on missing args
for (const [name, [, fn]] of Object.entries(AUDITED)) assert.ok(Array.isArray(fn()), name);
console.log("audit ok");
