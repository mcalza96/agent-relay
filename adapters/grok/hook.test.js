// Hook de grok: traduce el payload camelCase al evento común, aplica las
// reglas compartidas y devuelve la respuesta en el formato que grok acepta.
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { pedidoBorde, procesar, procesarEvento, relayArgv, sesionRelay } from "./hook.js";
import { inboxRoot } from "../lib/gestion.js";
import { FULL_LOG_MARKER } from "../lib/filtered_tests.js";

// Un worktree de dev: `.git` apunta al gitdir con el marcador, como deja
// `relay dev_worktree` en el gitdir de un worktree gestionado.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "hook-grok-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  writeFileSync(
    join(repo, ".agent-relay", "proyecto.toml"),
    '[tests]\nrunner = ["cargo test"]\n',
  );
  return { base, repo };
}

const shell = (repo, command) => ({
  toolName: "run_terminal_command",
  toolInput: { command },
  cwd: repo,
  sessionId: "s",
});

test("un comando de tests desnudo trae el comando envuelto en updatedInput", () => {
  const { repo } = scratchDev();
  const salida = procesar(shell(repo, "cargo test -p x"));
  const updated = salida?.hookSpecificOutput?.updatedInput;
  assert.ok(updated && typeof updated.command === "string", JSON.stringify(salida));
  assert.ok(updated.command.includes("cargo test -p x"), updated.command);
  assert.ok(updated.command.includes(FULL_LOG_MARKER), updated.command);
});

test("un comando prohibido vuelve deny: exit 2 con el motivo en stderr", () => {
  const { repo } = scratchDev();
  const url = pathToFileURL(join(import.meta.dirname, "hook.js")).href;
  const entrada = `const g = await import(${JSON.stringify(url)}); g.default.guard();`;
  const r = spawnSync(process.execPath, ["--input-type=module", "-e", entrada], {
    input: JSON.stringify(shell(repo, "rm -rf /Users/x/.agents/skills/scrum-kanban-agents")),
    encoding: "utf8",
  });
  assert.equal(r.status, 2, `stderr: ${r.stderr}`);
  assert.match(r.stderr, /bloqueado: skill-instalada/);
});

test("read_file fuera del worktree pasa por la regla común de lectura acotada", () => {
  const { repo } = scratchDev();
  const e = procesarEvento({
    toolName: "read_file",
    toolInput: { file_path: "/etc/hosts" },
    cwd: repo,
    sessionId: "s",
  });
  assert.equal(e?.tool, "read");
  assert.equal(e.input.filePath, "/etc/hosts");
  assert.equal(e.input.limit, 300);
});

test("fuera de relay el guard no actúa: sin buzón y fuera de un worktree de dev", () => {  const base = mkdtempSync(join(tmpdir(), "hook-grok-ajeno-"));
  const payload = shell(base, "git stash");
  assert.equal(sesionRelay(base, {}), false);
  assert.equal(procesarEvento(payload, {}), null);
  assert.equal(sesionRelay(base, { AGENT_RELAY_BUZON: "dev-T" }), true);
  const { repo } = scratchDev();
  assert.equal(sesionRelay(repo, {}), true);
});

// DESPERTAR-EN-BORDE: el Stop de grok es el borde de inactividad.
test("Stop de una sesión de relay pide relay borde idle; fuera de relay no", () => {
  const base = mkdtempSync(join(tmpdir(), "hook-grok-borde-"));
  const env = { AGENT_RELAY_BUZON: "PM-x", AGENT_RELAY_RELAY: JSON.stringify(["/bin/relay"]) };
  assert.deepEqual(
    pedidoBorde({ hook_event_name: "Stop", session_id: "s1", cwd: base }, env),
    ["/bin/relay", "borde", inboxRoot(base), "--sesion", "s1", "--estado", "idle"],
  );
  // ESTADO-POR-HOOKS-OPENCODE: the Stop entry hands the hook its grok pid.
  assert.deepEqual(
    pedidoBorde({ hook_event_name: "Stop", session_id: "s1", cwd: base }, { ...env, AGENT_RELAY_HOOK_PID: "4242" }),
    ["/bin/relay", "borde", inboxRoot(base), "--sesion", "s1", "--estado", "idle", "--pid", "4242"],
  );
  // El hook es global: fuera de relay (sin buzón ni worktree de dev) no actúa.
  assert.equal(pedidoBorde({ hook_event_name: "Stop", session_id: "s1", cwd: base }, {}), null);
  // Un evento de herramienta no es el borde.
  assert.equal(pedidoBorde(shell(base, "ls"), env), null);
  // Sin id de sesión no hay a quién reportar.
  assert.equal(pedidoBorde({ hook_event_name: "Stop", cwd: base }, env), null);
});

test("relayArgv prefiere el argv del entorno y cae a relay del PATH", () => {
  assert.deepEqual(
    relayArgv({ AGENT_RELAY_RELAY: '["python3","/x/relay.py"]' }),
    ["python3", "/x/relay.py"],
  );
  assert.deepEqual(relayArgv({ AGENT_RELAY_RELAY: "no json" }), ["relay"]);
  assert.deepEqual(relayArgv({}), ["relay"]);
});
