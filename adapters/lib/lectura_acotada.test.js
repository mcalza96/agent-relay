// LECTURA-ACOTADA: the nucleus decides (`relay lectura decidir`), the guard
// only forwards its verdict; the old cap stays as a fail-open backstop.
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  acotarLectura,
  enforceLecturaAcotada,
  LECTURA_LIMITE,
} from "./shell_guard.js";
import claude from "../claude/hook.js";
import codex from "../codex/hook.js";

// A scratch dev worktree: `.git` pointer plus marker, like `relay
// dev_worktree` leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "lectura-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  const root = join(base, "inbox");
  mkdirSync(root, { recursive: true });
  return { repo, root };
}

const read = (filePath, extra = {}) => ({
  tool: "read",
  sessionID: "s-1",
  input: { filePath, ...extra },
});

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

test("an allowed verdict lets the read through", () => {
  const { repo, root } = scratchDev();
  const seen = [];
  const event = read(join(repo, "a.rs"), { offset: 0, limit: 50 });
  enforceLecturaAcotada(root, event, repo, (args) => {
    seen.push(args);
    return "";
  });
  assert.ok(seen[0].includes("decidir"), seen);
  assert.ok(seen[0].includes(join(repo, "a.rs")), seen);
});

test("a bloqueado verdict throws with the nucleus text", () => {
  const { repo, root } = scratchDev();
  const event = read(join(repo, "big.rs"));
  const verdict = "bloqueado: lectura-acotada (big.rs tiene 301 líneas y se pidió sin rango). usa grep -n / mcview / codegraph y lee con offset+limit.";
  assert.throws(
    () => enforceLecturaAcotada(root, event, repo, () => verdict),
    (error) => {
      assert.match(String(error && error.message), /ya está en tu contexto|usa grep -n/);
      return true;
    },
  );
  assert.match(verdict, /usa grep -n/);
});

test("a reread verdict throws the already-in-context hint", () => {
  const { repo, root } = scratchDev();
  const event = read(join(repo, "big.rs"), { offset: 0, limit: 50 });
  assert.throws(
    () =>
      enforceLecturaAcotada(
        root,
        event,
        repo,
        () => "bloqueado: lectura-repetida (big.rs sin cambios desde tu última lectura). ya está en tu contexto.",
      ),
    /ya está en tu contexto/,
  );
});

test("a failing nucleus fails open and non-dev trees are untouched", () => {
  const { repo, root } = scratchDev();
  const event = read(join(repo, "big.rs"));
  enforceLecturaAcotada(root, event, repo, () => {
    throw new Error("spawn failed");
  });
  const plain = mkdtempSync(join(tmpdir(), "lectura-plain-"));
  const event2 = read(join(plain, "big.rs"));
  enforceLecturaAcotada(root, event2, plain, () => {
    throw new Error("must not be called outside a dev worktree");
  });
});

test("non-read tools and reads without a path pass through", () => {
  const { repo, root } = scratchDev();
  const calls = [];
  enforceLecturaAcotada(
    root,
    { tool: "shell", sessionID: "s", input: { command: "ls" } },
    repo,
    (args) => (calls.push(args), ""),
  );
  enforceLecturaAcotada(
    root,
    { tool: "read", sessionID: "s", input: {} },
    repo,
    (args) => (calls.push(args), ""),
  );
  assert.equal(calls.length, 0);
});

test("every harness translates read so the shared guard sees it", () => {
  for (const hook of [claude, codex]) {
    const event = hook.traducir({
      tool_name: "read",
      tool_input: { file_path: "/w/a.rs", offset: 0, limit: 50 },
      session_id: "s-9",
      cwd: "/w",
    });
    assert.equal(event && event.tool, "read", hook.id);
    assert.equal(event.input.filePath, "/w/a.rs", hook.id);
    assert.equal(event.input.limit, 50, hook.id);
    assert.equal(event.sessionID, "s-9", hook.id);
  }
});
