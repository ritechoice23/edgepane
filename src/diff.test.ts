import assert from "node:assert/strict";
import { diffLines, diffStats, withContext } from "./lib/diff.ts";

const t = (a: string, b: string) => diffLines(a, b).map((l) => l.t + l.s).join("|");
assert.equal(t("a\nb\nc", "a\nb\nc"), " a| b| c");
assert.equal(t("a\nb\nc", "a\nx\nc"), " a|-b|+x| c");
assert.equal(t("a\nc", "a\nb\nc"), " a|+b| c");
assert.equal(t("", "x"), "-|+x");
assert.deepEqual(diffStats(diffLines("a\nb", "a\nc\nd")), { added: 2, removed: 1 });

// long unchanged runs collapse around the change
const big = Array.from({ length: 50 }, (_, i) => `l${i}`).join("\n");
const ctx = withContext(diffLines(big, big.replace("l25", "X")), 2);
assert.ok(ctx.some((l) => l.t === "…" && l.n > 10));
assert.ok(ctx.length < 15);

// huge unrelated edits do not blow up
const a = Array.from({ length: 3000 }, (_, i) => `a${i}`).join("\n"), b = Array.from({ length: 3000 }, (_, i) => `b${i}`).join("\n");
assert.equal(diffLines(a, b).length, 6000);
console.log("diff ok");
