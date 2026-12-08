import assert from "node:assert";
import { bitsToMode, describeMode, isWorldWritable, modeToBits, validMode } from "./perms.js";

for (const m of ["644", "755", "600", "777", "000", "1777", "2755", "4755"]) assert.equal(bitsToMode(modeToBits(m)), m, m);
assert.equal(bitsToMode(modeToBits("0644")), "644");
assert.deepEqual(modeToBits("640").g, { r: true, w: false, x: false });
assert.ok(modeToBits("1777").sticky && modeToBits("4755").suid && modeToBits("2755").sgid);
assert.ok(validMode("644") && validMode("1777") && !validMode("888") && !validMode("64") && !validMode("64a"));
assert.ok(isWorldWritable("666") && !isWorldWritable("644"));
assert.deepEqual(describeMode("640", false), [["Owner", "can read it and change it"], ["Group", "can read it"], ["Everyone else", "has no access"]]);
assert.equal(describeMode("755", true)[2][1], "can see what is inside and open it");
assert.equal(describeMode("755", false)[0][1], "can read it, change it and run it");
console.log("perms tests passed");
