// LECTURA-ACOTADA: a read without `limit` is capped; an explicit one is kept.
import { test } from "node:test";
import assert from "node:assert/strict";
import { acotarLectura, LECTURA_LIMITE } from "./shell_guard.js";

test("a read without limit gets the cap", () => {
  const event = { tool: "read", input: { filePath: "/x/a.rs" } };
  acotarLectura(event);
  assert.equal(event.input.limit, LECTURA_LIMITE);
  assert.equal(event.input.filePath, "/x/a.rs");
});

test("an explicit limit and an offset are kept", () => {
  const event = { tool: "read", input: { filePath: "/x/a.rs", offset: 900, limit: 40 } };
  acotarLectura(event);
  assert.equal(event.input.limit, 40);
  assert.equal(event.input.offset, 900);
});

test("other tools are untouched", () => {
  const event = { tool: "shell", input: { command: "cat a" } };
  acotarLectura(event);
  assert.equal(event.input.limit, undefined);
});
