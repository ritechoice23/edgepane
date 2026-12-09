import assert from "node:assert/strict";
import { cellOf, fmtBytes, keyOf, parseErr, pkCols, qIdent, qLit, toCsv, toJson, toSql } from "./dbutil.ts";

assert.deepEqual(parseErr("NEED_SETUP|auto"), { code: "NEED_SETUP", msg: "auto" });
assert.deepEqual(parseErr("READONLY|This connection is read-only."), { code: "READONLY", msg: "This connection is read-only." });
assert.equal(parseErr("CONFIRM|This statement drops an object permanently.").code, "CONFIRM");
assert.equal(parseErr(new Error("boom")).msg, "boom");
assert.equal(parseErr("Access denied for user").code, "");
assert.equal(parseErr("DB_NOT_CONNECTED").code, "DB_NOT_CONNECTED");

assert.equal(fmtBytes(0), "0 B");
assert.equal(fmtBytes(1536), "1.5 KB");
assert.equal(fmtBytes(5 * 1024 ** 3), "5.0 GB");

assert.equal(qIdent("mysql", "a`b"), "`a``b`");
assert.equal(qIdent("postgres", 'a"b'), '"a""b"');
const BS = String.fromCharCode(92);
assert.equal(qLit("mysql", "it's " + BS), "'it''s " + BS + BS + "'");
assert.equal(qLit("postgres", "it's " + BS), "'it''s " + BS + "'");
assert.equal(qLit("mysql", null), "NULL");

const cols = [{ name: "id", key: "PRI" }, { name: "note", key: "" }];
assert.deepEqual(pkCols(cols), ["id"]);
assert.deepEqual(cellOf(null), { kind: "null" });
assert.deepEqual(cellOf(5), { kind: "value", value: "5" });
assert.deepEqual(keyOf(cols, ["7", "x"], ["id"]), [{ col: "id", cell: { kind: "value", value: "7" } }]);
assert.deepEqual(keyOf(cols, [null, "x"], ["id"]), [{ col: "id", cell: { kind: "null" } }]);

const rows = [["1", 'a,"b"'], ["2", null]];
assert.equal(toCsv(cols, rows), 'id,note\n1,"a,""b"""\n2,\n');
assert.deepEqual(JSON.parse(toJson(cols, rows)), [{ id: "1", note: 'a,"b"' }, { id: "2", note: null }]);
assert.equal(toSql("mysql", "t", cols, rows), "INSERT INTO `t` (`id`, `note`) VALUES ('1', 'a,\"b\"');\nINSERT INTO `t` (`id`, `note`) VALUES ('2', NULL);\n");
console.log("dbutil ok");
