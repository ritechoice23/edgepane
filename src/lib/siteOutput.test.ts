import test from "node:test";
import assert from "node:assert/strict";
import { filterOutput, outputStages, redactOutput } from "./siteOutput.ts";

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
