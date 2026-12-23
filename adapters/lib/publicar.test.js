// Only the owner publishes a release: no agent session creates one.
import { strict as assert } from "node:assert";
import test from "node:test";
import { isPublicarBlocked } from "./shell_guard.js";

test("creating a release is blocked, reading or naming it is not", () => {
  assert.equal(isPublicarBlocked("gh release create v1.0.0 a.tar.gz"), true);
  assert.equal(isPublicarBlocked("cd /tmp && GH_REPO=a/b gh release create v1"), true);
  assert.equal(isPublicarBlocked("gh release view v1.0.0"), false);
  assert.equal(isPublicarBlocked("echo gh release create"), false);
});
