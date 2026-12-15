import test from "node:test";
import assert from "node:assert/strict";
import { STUCK_AFTER_MIN, clearSecrets, filterOutput, isStuck, lostConnection, outputStages, redactOutput, registerSecrets } from "./siteOutput.ts";

test("deployment output masks credentials before searching and copying", () => {
  const text = redactOutput("DATABASE_URL=private-value\nAuthorization: Bearer private-value\nhttps://me:private-value@host.test/path\n-----BEGIN PRIVATE KEY-----\nprivate-value");
  assert.ok(!text.includes("private-value"));
  assert.match(text, /host.test/);
});
test("log filters combine without changing the original", () => {
  const text = "ready\nwarn: build\nfailed install\nbuild done";
  assert.equal(filterOutput(text, "BUILD", true), "warn: build");
  assert.equal(filterOutput(text, "", false), text);
});

test("stage selection includes retries and respects severity and search", () => {
  const text = "==> install\nwarning: npm\n==> build\nerror: compile\nStage build finished in 2s (exit 1)\nfailed recovery\n==> build\nwarning: compile";
  assert.deepEqual(outputStages(text), ["install", "build"]);
  assert.equal(filterOutput(text, "", true, "build"), "error: compile\nwarning: compile");
  assert.equal(filterOutput(text, "npm", false, "build"), "");
});

test("deployment output masks the secrets a deploy usually prints", () => {
  const samples: [string, string][] = [
    ["APP_KEY=base64:Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MA==", "Zm9vYmFy"],
    ["DB_PASS=hunter2hunter2", "hunter2"],
    ["DB_PASSWORD='p@ss w0rd!'", "w0rd"],
    ["STRIPE_KEY=pk_live_abcdef123456", "abcdef123456"],
    ["AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE", "AKIAIOSFODNN7EXAMPLE"],
    ['{"password":"correct-horse","user":"bob"}', "correct-horse"],
    ['{"token": "abc123def456"}', "abc123def456"],
    ['"token":"abc123def456"', "abc123def456"],
    ["connecting to mysql://root:s3cr3tpw@db.internal:3306/app", "s3cr3tpw"],
    ["redis://:redispw99@cache.internal:6379", "redispw99"],
    ["postgres://app:pgsecret@db/app", "pgsecret"],
    ["curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc123signature'", "eyJhbGciOiJIUzI1NiJ9"],
    ["header was Bearer abcdefghijklmnop12345", "abcdefghijklmnop12345"],
    ["using sk_live_51Habcdefghijklmnop", "51Habcdefghijklmnop"],
    ["npm config set //registry.npmjs.org/:_authToken npm_abcdefghijklmnopqrstuvwxyz0123456789", "abcdefghijklmnopqrstuvwxyz"],
    ["token npm_abcdefghijklmnopqrstuvwxyz0123456789 in the log", "abcdefghijklmnopqrstuvwxyz"],
    ["clientSecret: topsecretvalue", "topsecretvalue"],
    ["--password=cli-arg-secret", "cli-arg-secret"],
  ];
  for (const [line, secret] of samples) {
    const out = redactOutput("before\n" + line + "\nafter");
    assert.ok(!out.includes(secret), `${line} -> ${out}`);
    assert.match(out, /^before\n/);
    assert.match(out, /\nafter$/);
  }
  assert.match(redactOutput('{"password":"correct-horse","user":"bob"}'), /"user":"bob"/, "the rest of a JSON line survives");
  assert.match(redactOutput("mysql://root:pw123456@db.internal:3306/app"), /@db\.internal:3306\/app/);
});

test("ordinary build output is left alone", () => {
  for (const line of ["12 tests passed: all good", "Author: Someone <a@b.c>", "keyboard layout loaded", "Compiled in 1.2s", "ssh://git@github.com/a/b.git", "GET /api/users 200"]) {
    assert.equal(redactOutput(line), line);
  }
});

test("values loaded from the environment are masked wherever they appear", () => {
  const text = "the app said hello-secret-123 and again hello-secret-123, short is abc";
  assert.equal(redactOutput(text, ["hello-secret-123", "abc"]), "the app said [hidden] and again [hidden], short is abc");
  registerSecrets("site-a", ["registered-value-9"]);
  assert.ok(!redactOutput("x registered-value-9 y").includes("registered-value-9"));
  clearSecrets("site-a");
  assert.ok(redactOutput("x registered-value-9 y").includes("registered-value-9"));
});

test("a task is stuck only after minutes of silence, and only while it runs", () => {
  const start = 1_000_000;
  const job = { done: false, startedAt: start, activeAt: start };
  assert.equal(isStuck(job, start + (STUCK_AFTER_MIN * 60_000 - 1)), false);
  assert.equal(isStuck(job, start + STUCK_AFTER_MIN * 60_000), true);
  // output resets the clock
  assert.equal(isStuck({ ...job, activeAt: start + 9 * 60_000 }, start + STUCK_AFTER_MIN * 60_000), false);
  assert.equal(isStuck({ ...job, done: true, code: 0 }, start + 99 * 60_000), false);
  assert.equal(isStuck({ done: false }, start), false);
});

test("a finished task that lost its connection says so, one that never started does not", () => {
  assert.equal(lostConnection({ done: true, code: 255 }), true);
  assert.equal(lostConnection({ done: true, code: -1 }), true);
  assert.equal(lostConnection({ done: true, code: -1, notStarted: true }), false);
  assert.equal(lostConnection({ done: true, code: 1 }), false);
  assert.equal(lostConnection({ done: false, code: 255 }), false);
});
