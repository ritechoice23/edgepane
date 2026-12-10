import assert from "node:assert/strict";
import { bytes, scaleBytes } from "./format.ts";
import { fmtBytes, fmtReplBytes } from "./dbutil.ts";

// The three byte formats differ on purpose (units, decimals, edge cases); pin each one.
const table = (fn: (v: any) => string, rows: [any, string][]) => {
  for (const [input, want] of rows) assert.equal(fn(input), want, `${String(input)}`);
};

table(bytes, [
  [0, "0 B"], [1, "1 B"], [1023, "1023 B"], [1024, "1.0 KB"], [1536, "1.5 KB"], [102400, "100.0 KB"], [1048575, "1024.0 KB"],
  [1048576, "1.0 MB"], [5 * 1024 ** 3, "5.0 GB"], [1024 ** 4, "1.0 TB"], [1500 * 1024 ** 4, "1.5 PB"], [2000 * 1024 ** 5, "2000.0 PB"],
  [0.5, "1 B"], [1023.5, "1024 B"], [-5, "–"], [NaN, "–"], [Infinity, "–"], ["2048", "2.0 KB"], ["abc", "–"], [null, "0 B"], [undefined, "–"],
]);
assert.deepEqual([1536, 1e6, 1500 * 1024 ** 3].map((n) => bytes(n, 0)), ["2 KB", "977 KB", "1 TB"]);
assert.deepEqual([1536, 1e6, 1500 * 1024 ** 3].map((n) => bytes(n, 2)), ["1.50 KB", "976.56 KB", "1.46 TB"]);

table(fmtBytes, [
  [0, "0 B"], [1023, "1023 B"], [1024, "1.0 KB"], [1536, "1.5 KB"], [102400, "100 KB"], [102399, "100.0 KB"], [1048575, "1024 KB"],
  [5 * 1024 ** 3, "5.0 GB"], [1024 ** 4, "1.0 TB"], [1500 * 1024 ** 4, "1500 TB"], [1024 ** 5, "1024 TB"], [2000 * 1024 ** 5, "2048000 TB"],
  [0.5, "0.5 B"], [1023.5, "1023.5 B"], [-5, "-5 B"], [-2048, "-2048 B"], [NaN, "0 B"], [Infinity, "Infinity TB"], ["2048", "2.0 KB"],
  ["abc", "0 B"], [null, "0 B"], [undefined, "0 B"], [1e6, "977 KB"], [1e15, "909 TB"],
]);

table(fmtReplBytes, [
  [0, "0 bytes"], [1, "1 bytes"], [1023, "1,023 bytes"], [1024, "1.0 KB"], [1536, "1.5 KB"], [102400, "100.0 KB"], [1048575, "1024.0 KB"],
  [1048576, "1.0 MB"], [1073741824, "1.0 GB"], [5 * 1024 ** 3, "5.0 GB"], [1024 ** 4, "1024.0 GB"], [1500 * 1024 ** 4, "1536000.0 GB"],
  [0.5, "0.5 bytes"], [1023.5, "1,023.5 bytes"], [-5, "-5 bytes"], [-2048, "-2,048 bytes"], [NaN, "NaN bytes"], [Infinity, "Infinity GB"], [1e15, "931322.6 GB"],
]);

assert.deepEqual(scaleBytes(1536, ["B", "KB", "MB"]), { value: 1.5, unit: "KB", index: 1 });
assert.deepEqual(scaleBytes(10, ["B", "KB"]), { value: 10, unit: "B", index: 0 });
assert.deepEqual(scaleBytes(5 * 1024 ** 3, ["B", "KB", "MB"]), { value: 5 * 1024, unit: "MB", index: 2 });
console.log("format tests passed");
