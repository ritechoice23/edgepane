import assert from "node:assert/strict";
import test from "node:test";
import type { Cert } from "../types/manage.ts";
import { certOfSite, certState, covers, coversAll, daysText, reusable, sitesUsing } from "./certs.ts";

const le: Cert = { auth: null, subject: "a.com", issuer: "R3", notBefore: "", notAfter: "", selfSigned: false, fingerprint: "", used: true, path: "/etc/letsencrypt/live/a.com/fullchain.pem", paths: ["/etc/letsencrypt/live/a.com/cert.pem"], kind: "letsencrypt", name: "a.com", domains: ["a.com", "*.b.com"], daysLeft: 40, expires: 1 };

test("state thresholds", () => {
  assert.equal(certState({ ...le, daysLeft: -1 }), "expired");
  assert.equal(certState({ ...le, daysLeft: 0 }), "expiring");
  assert.equal(certState({ ...le, daysLeft: 14 }), "expiring");
  assert.equal(certState({ ...le, daysLeft: 15 }), "valid");
});

test("day text", () => {
  assert.equal(daysText({ daysLeft: 1 }), "expires in 1 day");
  assert.equal(daysText({ daysLeft: 0 }), "expires today");
  assert.equal(daysText({ daysLeft: -3 }), "expired 3 days ago");
});

test("wildcards cover one label only", () => {
  assert.ok(covers("*.b.com", "x.b.com"));
  assert.ok(!covers("*.b.com", "b.com"));
  assert.ok(!covers("*.b.com", "x.y.b.com"));
  assert.ok(covers("A.com", "a.COM"));
  assert.ok(coversAll(le, ["a.com", "x.b.com"]));
  assert.ok(!coversAll(le, []));
});

test("site to certificate matching", () => {
  assert.equal(certOfSite({ cert: le.paths[0] }, [le]), le);
  assert.equal(certOfSite({ cert: null }, [le]), null);
  assert.equal(sitesUsing(le, [{ ssl: true, cert: le.path }, { ssl: false, cert: le.path }, { ssl: true, cert: "/x" }]).length, 1);
  assert.equal(reusable([le, { ...le, name: null }, { ...le, daysLeft: -2 }], ["a.com"]).length, 1);
});
