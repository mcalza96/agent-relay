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
  const base = mkdtempSync(join(tmpdir(), "hook-claude-"));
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
  tool_name: "Bash",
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

test("con segundo plano se combinan: el fondo corre sobre el ya filtrado", () => {
  const { repo } = scratchDev();
  const salida = procesar(bash(repo, "cargo test -p x && npx tsc --noEmit"));
  const updated = salida?.hookSpecificOutput?.updatedInput;
  assert.ok(updated && typeof updated.command === "string", JSON.stringify(salida));
  assert.ok(updated.command.includes(FULL_LOG_MARKER), updated.command);
  assert.equal(updated.run_in_background, true);
});

test("sin reescritura ni fondo no hay salida", () => {
  const { repo } = scratchDev();
  assert.equal(procesar(bash(repo, "git status")), null);
});

// ESTADO-POR-HOOKS: the state report goes through `relay borde`, maps the
// claude events here and does nothing outside a relay launch (P5).
import { pedidoReporte } from "./hook.js";

test("el reporte de estado mapea los eventos de claude y nombra el proceso", () => {
  const env = { AGENT_RELAY_AGENTE: "tok-1", AGENT_RELAY_RELAY: '["/bin/relay"]', AGENT_RELAY_HOOK_PID: "4242" };
  const pago = evento => ({ hook_event_name: evento, session_id: "s-1", cwd: tmpdir() });
  const trabajando = pedidoReporte(pago("UserPromptSubmit"), env);
  assert.deepEqual(trabajando.slice(0, 2), ["/bin/relay", "borde"]);
  assert.deepEqual(trabajando.slice(3), ["--sesion", "s-1", "--estado", "working", "--pid", "4242"]);
  assert.equal(pedidoReporte(pago("SessionStart"), env)[6], "working");
  assert.equal(pedidoReporte(pago("Stop"), env)[6], "idle");
  assert.equal(pedidoReporte(pago("StopFailure"), env)[6], "idle");
  assert.equal(pedidoReporte(pago("SessionEnd"), env)[6], "ended");
  assert.equal(pedidoReporte(pago("PreToolUse"), env), null);
});

test("a turn that ends in an error says why, on one line; a normal stop does not", () => {
  const env = { AGENT_RELAY_AGENTE: "tok-1", AGENT_RELAY_RELAY: '["/bin/relay"]' };
  const pago = (evento, extra) => ({ hook_event_name: evento, session_id: "s-1", cwd: tmpdir(), ...extra });
  const fallo = extra => pedidoReporte(pago("StopFailure", extra), env).slice(-2);
  assert.deepEqual(
    fallo({ error: "invalid_request", last_assistant_message: "Autocompact is thrashing:\n the context refilled" }),
    ["--fallo", "Autocompact is thrashing: the context refilled"]);
  assert.deepEqual(fallo({ error: "rate_limit" }), ["--fallo", "rate_limit"]);
  assert.deepEqual(fallo({}), ["--fallo", "unknown error"]);
  assert.deepEqual(fallo({ error: "-- 529 overloaded" }), ["--fallo", "529 overloaded"]);
  assert.deepEqual(fallo({ error: "--" }), ["--fallo", "unknown error"]);
  assert.ok(!pedidoReporte(pago("Stop", { last_assistant_message: "done" }), env).includes("--fallo"));
});

test("sin AGENT_RELAY_AGENTE el reporte no hace nada", () => {
  const pago = { hook_event_name: "Stop", session_id: "s-1", cwd: tmpdir() };
  assert.equal(pedidoReporte(pago, { AGENT_RELAY_RELAY: '["/bin/relay"]' }), null);
  const sinPid = pedidoReporte(pago, { AGENT_RELAY_AGENTE: "t" });
  assert.ok(!sinPid.includes("--pid"), JSON.stringify(sinPid));
});

// Claude names the edited file `file_path`. The rules read the common event,
// so an edit that is not translated reaches them without a path and passes.
import { pathToFileURL } from "node:url";
import { scratch } from "../lib/tests/guard_scratch.js";

test("an edit or a write is judged by the file it names", async (t) => {
  const { skill, gestion, repo, link, dev } = scratch();
  const guard = await import(pathToFileURL(join(skill, "adapters", "claude", "hook.js")).href);
  const run = (tool_name, cwd, file_path) => guard.procesar({
    tool_name, cwd, session_id: "ses-old",
    tool_input: { file_path, old_string: "x", new_string: "y", content: "y" },
  });
  for (const tool of ["Edit", "Write"]) {
    const blocked = [
      ["escritura-principal", dev, join(repo, "a.rs")],
      ["escritura-principal", dev, join(link, "a.rs")],
      ["status-solo-statuspy", dev, join(gestion, "epic-a", "STATUS.md")],
      ["sesion-relevada", repo, join(gestion, "notes.md")],
    ];
    for (const [rule, cwd, path] of blocked) {
      await t.test(`${tool}: ${rule} on ${path.slice(path.lastIndexOf("edit-list-"))}`, () =>
        assert.throws(() => run(tool, cwd, path), (err) => err.message.startsWith(`bloqueado: ${rule}`)));
    }
    await t.test(`${tool}: the dev's own file and a file outside the project pass`, () => {
      assert.equal(run(tool, dev, join(dev, "a.rs")), null);
      assert.equal(run(tool, dev, join(tmpdir(), "notes.txt")), null);
    });
  }
});
