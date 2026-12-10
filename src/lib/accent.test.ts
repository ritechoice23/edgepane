// Run: node src/lib/accent.test.ts
import assert from "node:assert/strict";
import { ACCENTS, autoAccent, isAccent, resolveAccent } from "./accent.ts";

// a known choice always wins
for (const a of ACCENTS) assert.equal(resolveAccent("any-id", a), a);

// anything else (missing, empty, a colour from a newer version, hand-edited junk) falls back to the automatic one
for (const bad of [undefined, null, "", "magenta", "TEAL", " teal", "teal ", "__proto__", "constructor"]) {
  assert.equal(resolveAccent("srv-1", bad), autoAccent("srv-1"), `fallback for ${String(bad)}`);
  assert.equal(isAccent(bad), false);
}
assert.equal(isAccent(42), false);

// automatic colour is stable for a server and always a palette member
for (const id of ["a", "srv-1", "9f1c2e7a-4b1d-4d0e-9c1e-0a1b2c3d4e5f", "", "ünï-çødé"]) {
  assert.equal(autoAccent(id), autoAccent(id));
  assert.ok(isAccent(autoAccent(id)));
}

// ids spread over the whole palette, so a fleet is not one colour
const seen = new Set<string>();
for (let i = 0; i < 400; i++) seen.add(autoAccent(`server-${i}`));
assert.equal(seen.size, ACCENTS.length, "every colour is reachable");

// and no colour hogs the fleet (each should land near 1/8 of 800 ids)
const counts = new Map<string, number>();
for (let i = 0; i < 800; i++) counts.set(autoAccent(`id-${i}`), (counts.get(autoAccent(`id-${i}`)) || 0) + 1);
for (const [a, n] of counts) assert.ok(n > 50 && n < 160, `${a} got ${n} of 800`);

console.log("accent ok");
