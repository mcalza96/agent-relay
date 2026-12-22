// LECTURA-ACOTADA: a read without `limit` is capped; an explicit one is kept.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  LECTURA_LIMITE,
  acotarLectura,
  aplicarReglasCompartidas,
  enforceBoundedRead,
} from "./shell_guard.js";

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

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "lectura-acotada-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "relay-dev.json"), JSON.stringify({ id: "T-1" }));
  const root = join(base, "inbox");
  mkdirSync(root, { recursive: true });
  return { base, repo, root };
}

const read = (input) => ({ tool: "read", sessionID: "s", input });

test("an unranged read the nucleus rejects throws the verdict verbatim", () => {
  const { repo, root } = scratchDev();
  const ejecutar = (args) => {
    assert.deepEqual(
      args.slice(0, 4),
      ["lectura", "decidir", "--sesion", "s"],
    );
    assert.ok(args.includes("src/big.rs"));
    return "bloqueado: lectura-acotada (src/big.rs tiene 301 líneas y se pidió sin rango). usa grep -n / mcview / codegraph y lee con offset+limit.\n";
  };
  assert.throws(
    () => enforceBoundedRead(root, read({ filePath: "src/big.rs" }), repo, ejecutar),
    (err) => err.message.startsWith("bloqueado: lectura-acotada"),
  );
});

test("a ranged read and an allow pass without throwing", () => {
  const { repo, root } = scratchDev();
  const ejecutar = (args) => {
    assert.ok(args.includes("--limit"));
    return "";
  };
  enforceBoundedRead(root, read({ filePath: "src/big.rs", limit: 50 }), repo, ejecutar);
  enforceBoundedRead(root, read({ filePath: "src/big.rs" }), repo, () => "");
});

test("a reread verdict throws the already-in-context hint", () => {
  const { repo, root } = scratchDev();
  assert.throws(
    () =>
      enforceBoundedRead(root, read({ filePath: "src/big.rs", offset: 0, limit: 50 }), repo, () =>
        "bloqueado: lectura-repetida (src/big.rs sin cambios desde tu última lectura). ya está en tu contexto.",
      ),
    (err) => err.message.includes("ya está en tu contexto"),
  );
});

test("outside a dev worktree and on executor failure the read passes", () => {
  const { root } = scratchDev();
  const plain = mkdtempSync(join(tmpdir(), "lectura-acotada-plain-"));
  let called = false;
  enforceBoundedRead(root, read({ filePath: "src/big.rs" }), plain, () => {
    called = true;
    return "bloqueado: lectura-acotada (x). y.";
  });
  assert.equal(called, false);
  const { repo } = scratchDev();
  enforceBoundedRead(root, read({ filePath: "src/big.rs" }), repo, () => {
    throw new Error("spawn failed");
  });
});

test("a dev read flows through the shared guard fail-open without a binary", () => {
  const { repo, root } = scratchDev();
  const event = read({ filePath: "src/big.rs" });
  aplicarReglasCompartidas(root, event, repo);
  assert.equal(event.input.limit, LECTURA_LIMITE);
});
