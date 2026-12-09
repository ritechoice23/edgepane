import assert from "node:assert/strict";
import test from "node:test";
import { connStateText, jumpMessage, parseJumpError } from "./jump.ts";

test("an unknown jump host key carries the fingerprint and where it came from", () => {
  assert.deepEqual(parseJumpError("JUMP_HOSTKEY_UNKNOWN|SHA256:abc|gw.example.com:2200"), { kind: "unknown", fp: "SHA256:abc", host: "gw.example.com", port: 2200 });
  assert.deepEqual(parseJumpError("JUMP_HOSTKEY_UNKNOWN|SHA256:abc|[::1]:22"), { kind: "unknown", fp: "SHA256:abc", host: "[::1]", port: 22 });
});

test("a changed jump host key and a missing login are told apart", () => {
  const m = parseJumpError("JUMP_HOSTKEY_MISMATCH|SHA256:old|SHA256:new|gw:22");
  assert.deepEqual(m, { kind: "mismatch", expected: "SHA256:old", got: "SHA256:new", host: "gw:22" });
  assert.match(jumpMessage(m!), /CHANGED/);
  const n = parseJumpError("JUMP_NO_SECRET|Bastion");
  assert.deepEqual(n, { kind: "nosecret", name: "Bastion" });
  assert.match(jumpMessage(n!), /no saved login/);
});

test("ordinary errors are not mistaken for jump errors", () => {
  assert.equal(parseJumpError("HOSTKEY_UNKNOWN|SHA256:abc"), null);
  assert.equal(parseJumpError("Jump server gw: Sign-in failed"), null);
  assert.equal(parseJumpError("JUMP_HOSTKEY_UNKNOWN|only-two"), null);
});

test("connection recovery reads as a sentence", () => {
  const base = { id: "c1", label: "web1", attempt: 1, max: 12, error: "" };
  assert.match(connStateText({ ...base, state: "reconnecting" }), /Reconnecting/);
  assert.match(connStateText({ ...base, state: "connected" }), /Reconnected to web1/);
  assert.match(connStateText({ ...base, state: "lost", error: "Timed out" }), /Timed out/);
});
