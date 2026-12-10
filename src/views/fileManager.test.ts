import assert from "node:assert/strict";
import { test } from "node:test";
import { joinLocal, keepBothName, rangeSelection, validName } from "./fileManager.ts";

test("local downloads reject path traversal and reserved Windows names", () => {
  assert.throws(() => joinLocal("C:\\Downloads", ".."));
  assert.throws(() => joinLocal("C:\\Downloads", "dir\\other"));
  assert.throws(() => joinLocal("C:\\Downloads", "file:stream"));
  assert.throws(() => joinLocal("C:\\Downloads", "CON.txt"));
  assert.equal(joinLocal("C:\\", "file.txt"), "C:\\file.txt");
  assert.equal(joinLocal("/home/user", "dir\\other"), "/home/user/dir\\other");
  assert.equal(validName(".env"), true);
  assert.equal(validName("../other"), false);
});

test("keep both preserves extensions and does not split dotfiles or folders", () => {
  assert.equal(keepBothName("backup.tar.gz", 2, false), "backup (2).tar.gz");
  assert.equal(keepBothName(".env", 2, false), ".env (2)");
  assert.equal(keepBothName("site.example", 2, true), "site.example (2)");
});

test("shift selection follows the visible list in either direction", () => {
  assert.deepEqual(rangeSelection(["a", "c", "d"], "d", "a"), ["a", "c", "d"]);
  assert.deepEqual(rangeSelection(["c", "d"], "a", "d"), ["d"]);
});
