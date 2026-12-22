// FILTERED-TESTS (devolución): lo que `aplicarReglasCompartidas` reescribe
// (el comando de tests filtrado) llega al harness en
// `hookSpecificOutput.updatedInput.command`, no se pierde.
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import assert from "node:assert/strict";
import { procesar } from "./hook.js";
import { FULL_LOG_MARKER } from "../lib/filtered_tests.js";

// Un worktree de dev: `.git` apunta al gitdir con el marcador, como deja
// `relay dev_worktree` en el gitdir de un worktree gestionado.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "hook-codex-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "relay-dev.json"), JSON.stringify({ id: "T-1" }));
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  writeFileSync(
    join(repo, ".agent-relay", "proyecto.toml"),
    '[tests]\nrunner = ["cargo test"]\n',
  );
  return { base, repo };
}

const bash = (repo, command) => ({
  tool_name: "bash",
  tool_input: { command },
  cwd: repo,
  session_id: "s",
});

test("un comando de tests desnudo trae el comando envuelto en updatedInput", () => {
  const { repo } = scratchDev();
  const salida = procesar(bash(repo, "cargo test -p x"));
  const updated = salida?.hookSpecificOutput?.updatedInput;
  assert.ok(updated && typeof updated.command === "string", JSON.stringify(salida));
  assert.ok(updated.command.includes("cargo test -p x"), updated.command);
  assert.ok(updated.command.includes(FULL_LOG_MARKER), updated.command);
});

test("con segundo plano se combinan: el fondo envuelve el ya filtrado", () => {
  const { repo } = scratchDev();
  const salida = procesar(bash(repo, "cargo test -p x && npx tsc --noEmit"));
  const updated = salida?.hookSpecificOutput?.updatedInput;
  assert.ok(updated && typeof updated.command === "string", JSON.stringify(salida));
  assert.ok(updated.command.includes(FULL_LOG_MARKER), updated.command);
  assert.match(updated.command, /^nohup sh -c /);
});
