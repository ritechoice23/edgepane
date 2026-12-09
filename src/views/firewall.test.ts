import assert from "node:assert";
import type { FwRule, FwStatus, Listening, NewRule } from "../types/security.ts";
import { editable, exposure, ruleToForm, sameApartFromNote, labelPorts, portCovers, ruleTitle, touchesSsh, validAddr, validPorts } from "./firewall.ts";

assert.ok(portCovers("80", 80) && portCovers("8000-8100", 8050) && portCovers("80,443", 443));
assert.ok(!portCovers("8000-8100", 8101) && !portCovers("80", 8));

assert.ok(validPorts("") && validPorts("80") && validPorts("80, 443") && validPorts("8000-8100") && validPorts("8000:8100"));
assert.ok(!validPorts("0") && !validPorts("70000") && !validPorts("90-80") && !validPorts("80;ls") && !validPorts("abc"));

assert.ok(validAddr("203.0.113.7") && validAddr("10.0.0.0/8") && validAddr("2001:db8::1") && validAddr("2001:db8::/32"));
assert.ok(!validAddr("300.1.1.1") && !validAddr("10.0.0.0/33") && !validAddr("host.name") && !validAddr("1.2.3") && !validAddr("1.2.3.4/x"));

assert.equal(labelPorts("Nginx Full"), "80,443");
assert.equal(labelPorts("ssh"), "22");

const rule = (o: Partial<FwRule>): FwRule => ({ action: "allow", direction: "in", port: "", proto: "", from: "Anywhere", label: "", comment: "", family: "both", refs: [], ...o });
const fw = (rules: FwRule[], extra: Partial<FwStatus> = {}): Pick<FwStatus, "active" | "defaultIn" | "rules"> => ({ active: true, defaultIn: "deny", rules, ...extra });
const l = (port: number, o: Partial<Listening> = {}): Listening => ({ proto: "tcp", port, addr: "", process: "", local: false, ...o });

assert.equal(exposure(l(3306, { local: true }), fw([])).state, "local");
assert.equal(exposure(l(80), fw([], { active: false })).state, "off");
assert.deepEqual(exposure(l(80), fw([])), { state: "blocked", byDefault: true });
assert.equal(exposure(l(80), fw([rule({ port: "80", proto: "tcp" })])).state, "open");
assert.equal(exposure(l(80), fw([rule({ label: "Nginx Full" })])).state, "open");
assert.equal(exposure(l(80), fw([rule({ port: "80", from: "10.0.0.0/8" })])).state, "limited");
assert.equal(exposure(l(80), fw([rule({ port: "80", proto: "udp" })])).state, "blocked");
assert.equal(exposure(l(22), fw([rule({ action: "deny", from: "198.51.100.9" }), rule({ port: "22" })])).state, "blocked", "first match wins");
assert.equal(exposure(l(9000), fw([], { defaultIn: "allow" })).state, "open");
assert.equal(exposure(l(22), fw([rule({ port: "22", direction: "out" })])).state, "blocked", "outgoing rules do not open a port");

assert.ok(touchesSsh(rule({ port: "22", proto: "tcp" }), [22]));
assert.ok(touchesSsh(rule({ label: "ssh" }), [22]));
assert.ok(touchesSsh(rule({ port: "2200-2300" }), [2222]));
assert.ok(!touchesSsh(rule({ port: "22", action: "deny" }), [22]));
assert.ok(!touchesSsh(rule({ port: "80" }), [22]));

assert.equal(ruleTitle(rule({ port: "443", proto: "tcp" })), "Secure web");
assert.equal(ruleTitle(rule({ label: "Nginx Full" })), "Nginx Full");
assert.equal(ruleTitle(rule({ port: "7777" })), "Port 7777");
assert.equal(ruleTitle(rule({ from: "1.2.3.4" })), "All traffic");
assert.ok(editable(rule({ port: "80" })) && editable(rule({ label: "ssh" })) && !editable(rule({ label: "Some Profile" })) && !editable(rule({ direction: "fwd", port: "1" })));
const f = ruleToForm(rule({ port: "3306", proto: "tcp", from: "10.0.0.0/24", comment: "db" }));
assert.deepEqual([f.preset, f.scope, f.from, f.comment, f.direction], ["mysql", "ip", "10.0.0.0/24", "db", "in"]);
assert.equal(ruleToForm(rule({ port: "80", proto: "tcp" })).scope, "any");
const n = (o: Partial<NewRule>): NewRule => ({ action: "allow", direction: "in", proto: "tcp", port: "80", from: "", comment: "", ...o });
assert.ok(sameApartFromNote(rule({ port: "80", proto: "tcp", comment: "a" }), n({ comment: "b" })));
assert.ok(!sameApartFromNote(rule({ port: "80", proto: "tcp" }), n({ port: "8080" })));
assert.ok(!sameApartFromNote(rule({ port: "80", proto: "tcp" }), n({ from: "1.2.3.4" })));
assert.ok(sameApartFromNote(rule({ port: "8000-8100", proto: "tcp" }), n({ port: "8000-8100" })));
console.log("firewall tests passed");
