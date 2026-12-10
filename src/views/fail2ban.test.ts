// Run: node src/views/fail2ban.test.ts
import assert from "node:assert/strict";
import { allBanned, allowUnion, fmtDuration, jailSentence, parseDuration, shortDuration, validIp, validIpOrNet } from "./fail2ban.ts";
import type { F2bJail } from "../types/security.ts";

assert.equal(fmtDuration(-1), "forever");
assert.equal(fmtDuration(600), "10 minutes");
assert.equal(fmtDuration(60), "1 minute");
assert.equal(fmtDuration(3600), "1 hour");
assert.equal(fmtDuration(86400), "1 day");
assert.equal(fmtDuration(604800), "1 week");
assert.equal(fmtDuration(90), "90 seconds");
assert.equal(fmtDuration(5400), "90 minutes");

assert.equal(shortDuration(600), "10m");
assert.equal(shortDuration(172800), "2d");
assert.equal(shortDuration(-1), "forever");
assert.equal(shortDuration(45), "45s");

assert.equal(parseDuration("10m"), 600);
assert.equal(parseDuration("1h"), 3600);
assert.equal(parseDuration(" 2 days "), 172800);
assert.equal(parseDuration("1w"), 604800);
assert.equal(parseDuration("90"), 90);
assert.equal(parseDuration("Forever"), -1);
assert.equal(parseDuration("-1"), -1);
assert.equal(parseDuration("0"), null);
assert.equal(parseDuration("0m"), null);
assert.equal(parseDuration("abc"), null);
assert.equal(parseDuration("1x"), null);
assert.equal(parseDuration(""), null);
for (const secs of [30, 600, 3600, 86400, 604800, -1]) assert.equal(parseDuration(shortDuration(secs)), secs);

assert.ok(validIp("203.0.113.7"));
assert.ok(validIp("2001:db8::1"));
assert.ok(validIp("::1"));
assert.ok(!validIp("256.1.1.1"));
assert.ok(!validIp("1.2.3"));
assert.ok(!validIp("1.2.3.4; reboot"));
assert.ok(!validIp("10.0.0.0/24"));
assert.ok(!validIp(""));
assert.ok(!validIp("a:::b"));
assert.ok(validIpOrNet("10.0.0.0/24"));
assert.ok(validIpOrNet("2001:db8::/32"));
assert.ok(!validIpOrNet("10.0.0.0/33"));
assert.ok(!validIpOrNet("10.0.0.0/24/1"));
assert.ok(!validIpOrNet("10.0.0.0/"));

const jail = (name: string, banned: string[], ignore: string[]): F2bJail => ({ name, currentlyFailed: 0, totalFailed: 0, currentlyBanned: banned.length, totalBanned: banned.length, banned, source: "", banTime: 600, findTime: 600, maxRetry: 5, ignore });
const jails = [jail("sshd", ["1.1.1.1", "2.2.2.2"], ["127.0.0.0/8", "::1", "10.0.0.5"]), jail("nginx", ["1.1.1.1"], ["127.0.0.0/8", "10.0.0.5", "10.0.0.9"])];
assert.deepEqual(allBanned(jails), [{ ip: "1.1.1.1", jail: "sshd" }, { ip: "2.2.2.2", jail: "sshd" }, { ip: "1.1.1.1", jail: "nginx" }]);
assert.deepEqual(allowUnion(jails), [{ ip: "10.0.0.5", inJails: 2 }, { ip: "10.0.0.9", inJails: 1 }]);

assert.equal(jailSentence(3600, 600, 5), "Ban an address for 1 hour after 5 failed attempts within 10 minutes.");
assert.equal(jailSentence(-1, 60, 1), "Ban an address forever after 1 failed attempt within 1 minute.");
console.log("fail2ban helpers ok");
