import { test } from "node:test";
import assert from "node:assert/strict";
import { canCloseWorkspace, registerWorkspaceGuard } from "./appState.ts";

test("disconnect checks only the target server and quitting checks every workspace", () => {
  const unregister = registerWorkspaceGuard("editing", () => false);
  try {
    assert.equal(canCloseWorkspace("other"), true);
    assert.equal(canCloseWorkspace("editing"), false);
    assert.equal(canCloseWorkspace(), false);
  } finally {
    unregister();
  }
  assert.equal(canCloseWorkspace(), true);
});
