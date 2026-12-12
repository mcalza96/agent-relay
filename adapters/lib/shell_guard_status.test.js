// FUENTE-UNICA step 2: STATUS.md is a generated view. Hand edits stay
// blocked; the native `relay status` writer is the one exception.
import { strict as assert } from "node:assert";
import test from "node:test";
import {
  esRutaStatus,
  statusSoloStatuspy,
  statusSoloStatuspyEvento,
} from "./shell_guard.js";

test("board paths are recognized, other files are not", () => {
  assert.equal(esRutaStatus("/gestion/epic-rust/STATUS.md"), true);
  assert.equal(esRutaStatus("epic-x/STATUS.md"), true);
  assert.equal(esRutaStatus("/gestion/epic-rust/tickets/T-1.md"), false);
  assert.equal(esRutaStatus("/repo/README.md"), false);
});

test("direct writes to the generated board are blocked", () => {
  assert.ok(statusSoloStatuspyEvento({
    tool: "write",
    input: { path: "/gestion/epic-rust/STATUS.md" },
  }));
  assert.ok(statusSoloStatuspyEvento({
    tool: "edit",
    input: { path: "/gestion/epic-rust/STATUS.md" },
  }));
  assert.ok(statusSoloStatuspy(
    "echo x | tee /gestion/epic-rust/STATUS.md", "/gestion"));
  assert.ok(statusSoloStatuspy(
    "sed -i 's/pending/dropped/' /gestion/epic-rust/STATUS.md", "/gestion"));
  assert.ok(statusSoloStatuspy(
    "echo x > /gestion/epic-rust/STATUS.md", "/gestion"));
});

test("reads and the native status writer pass", () => {
  assert.equal(statusSoloStatuspy("cat /gestion/epic-rust/STATUS.md", "/gestion"), null);
  assert.equal(statusSoloStatuspy("grep pending /gestion/epic-rust/STATUS.md", "/gestion"), null);
  assert.equal(
    statusSoloStatuspy("relay status marcar /gestion T-1 deferred --nota espera", "/gestion"),
    null);
  assert.equal(
    statusSoloStatuspy("relay status sincronizar /gestion", "/gestion"),
    null);
  assert.equal(statusSoloStatuspyEvento({
    tool: "read",
    input: { path: "/gestion/epic-rust/STATUS.md" },
  }), null);
});
