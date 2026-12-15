import test from "node:test";
import assert from "node:assert/strict";
import { isIp, isIPv4, isIPv6 } from "./ipAddress.ts";

test("IPv4 needs four decimal parts", () => {
  for (const ok of ["203.0.113.7", "0.0.0.0", "255.255.255.255", "10.0.0.1"]) assert.equal(isIPv4(ok), true, ok);
  for (const bad of ["..", "1.2.3", "1.2.3.4.5", "256.1.1.1", "01.2.3.4", "1.2.3.", "a.b.c.d", "1.2.3.4/24", "dead.beef", ""]) assert.equal(isIPv4(bad), false, bad);
});

test("IPv6 allows one :: and an IPv4 tail", () => {
  for (const ok of ["::1", "::", "2001:db8::1", "2001:0db8:0000:0000:0000:0000:0000:0001", "fe80::1", "::ffff:192.0.2.1", "1:2:3:4:5:6:7:8", "1::8"]) assert.equal(isIPv6(ok), true, ok);
  for (const bad of ["1:2:3:4:5:6:7", "1:2:3:4:5:6:7:8:9", "1::2::3", ":::", "12345::1", "g::1", "fe80::1%eth0", "1:2:3:4:5:6:7::8", "::ffff:999.0.0.1", ":", "a:b"]) assert.equal(isIPv6(bad), false, bad);
});

test("isIp trims and accepts either family but nothing else", () => {
  assert.equal(isIp(" 203.0.113.7 "), true);
  assert.equal(isIp("2001:db8::1"), true);
  assert.equal(isIp("dead.beef"), false);
  assert.equal(isIp("ab:cd"), false);
  assert.equal(isIp("1.2.3.4 5.6.7.8"), false);
});
