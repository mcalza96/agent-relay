// TESTS-EN-EL-HOOK: a dev test run leaves its full output in a file of the
// worktree and gets back, besides its own view, the failure summary (with the
// whole panic message), what the gate's selection would run that this run did
// not cover, and whether a red also fails on main or is a known flaky.
//
// The shared pre-tool hook rewrites the command before the harness runs it,
// which keeps the rule identical in every harness (opencode, claude, codex all
// call `aplicarReglasCompartidas`). The runner is the project's (`[tests]
// runner` in `.agent-relay/proyecto.toml`), never a language baked here: this
// module only splits the shell and redirects output. Reading the log, the
// selection and the book is the core's job (`relay tests resumen`).
import { basename, dirname, join } from "node:path";
import { devWorktree } from "./gestion.js";
import { relayArgv } from "./relay.js";
import { shellSegments } from "./shell_guard.js";
import { listaDeSeccion, proyectoSeccion } from "./toml_seccion.js";

// Markers kept by the fallback filter when the core cannot run: failing
// tests, the `failures:` list header, panic locations, compile errors and
// the summary lines an all-green run reduces to.
export const TEST_OUTPUT_PATTERN =
  "FAILED|panicked at|^failures:|test result:|^error";

// Marker the wrapper prints, so a retry never wraps an already wrapped
// command.
export const FULL_LOG_MARKER = "salida completa en";

// Rule name recorded in the hook log when the summary could not be computed.
export const TESTS_CONTEXT_RULE = "tests-contexto";

const CONFIG_SECTION = "tests";

// `[tests] runner` of the project: command prefixes that start a test run.
// Empty when the section is absent, so the hook changes nothing.
export function testsRunner(projectDir) {
  const cuerpo = proyectoSeccion(projectDir, CONFIG_SECTION);
  if (cuerpo === null) return [];
  return listaDeSeccion(cuerpo, "runner")
    .map((r) => String(r).replace(/\s+/g, " ").trim())
    .filter(Boolean);
}

function isEnvAssignment(word) {
  return /^[A-Za-z_][A-Za-z0-9_]*=/.test(word);
}

// One shell segment starts a test run: its argv (after env assignments)
// begins with one of the runner prefixes, word by word.
function esSegmentoDeTests(words, runner) {
  const argv = words.filter((w) => w && !isEnvAssignment(w));
  if (!argv.length) return false;
  const texto = argv.join(" ");
  return runner.some((r) => texto === r || texto.startsWith(`${r} `));
}

// Top-level pipeline stages, quotes respected: `a | b` is two, `a || b` one.
function dividirPipeline(command) {
  const stages = [];
  let actual = "";
  let comilla = null;
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (comilla) {
      actual += c;
      if (c === comilla) comilla = null;
    } else if (c === "\\") {
      actual += c + (command[++i] || "");
    } else if (c === '"' || c === "'") {
      comilla = c;
      actual += c;
    } else if (c === "|" && command[i + 1] !== "|" && command[i - 1] !== "|") {
      stages.push(actual);
      actual = "";
    } else actual += c;
  }
  stages.push(actual);
  return stages;
}

// Whether `texto` carries a top-level command separator outside quotes: a
// stage with one is not a plain filter and is never redirected.
function separadoresEn(texto) {
  let comilla = null;
  for (let i = 0; i < texto.length; i++) {
    const c = texto[i];
    if (comilla) {
      if (c === comilla) comilla = null;
    } else if (c === "\\") i++;
    else if (c === '"' || c === "'") comilla = c;
    else if (c === ";" || c === "&" || c === "\n" || c === "`") return true;
    else if (c === "$" && texto[i + 1] === "(") return true;
  }
  return false;
}

// The first-stage words that are neither empty nor a plain `cd …` prefix.
function segmentosDeTrabajo(stage) {
  return shellSegments(stage).filter((words) => words.length && !esCd(words));
}

function esCd(words) {
  return words[0] === "cd" || basename(words[0]) === "cd";
}

// A run the hook can rewrite: the first stage carries a test run (after
// optional `cd …` prefixes) and every later stage is a plain filter. Null
// keeps the command exactly as the dev wrote it.
export function planDeCorrida(command, runner) {
  const texto = String(command || "");
  if (!texto.trim() || texto.includes("<<") || texto.includes(FULL_LOG_MARKER)) return null;
  if (!runner || !runner.length) return null;
  const stages = dividirPipeline(texto);
  // `2>&1` is part of the test invocation, not a segment of its own.
  const limpia = stages[0].replace(/2>&1/g, " ").replace(/&>/g, " ");
  const trabajo = segmentosDeTrabajo(limpia);
  if (!trabajo.some((words) => esSegmentoDeTests(words, runner))) return null;
  if (stages.slice(1).some(separadoresEn)) return null;
  // A redirect of its own means the dev already manages this output.
  if (limpia.includes(">")) return null;
  return { stages };
}

export function isTestCommand(command, runner) {
  return planDeCorrida(command, runner) !== null;
}

function shellQuote(value) {
  return `'${String(value).replace(/'/g, `'\\''`)}'`;
}

// The core call that reads the log after the run, quoted for the shell.
function resumenCmd({ relay, logFile, trabajo, sesion, registro, comando }) {
  const argv = [
    ...relay.map(shellQuote),
    "tests", "resumen",
    "--log", '"$relay_tests_log"',
    "--codigo", '"$relay_tests_codigo"',
    "--worktree", shellQuote(trabajo),
    "--comando", shellQuote(comando),
  ];
  if (registro) argv.push("--registro", shellQuote(registro), "--sesion", shellQuote(sesion));
  const disponible = `command -v ${shellQuote(relay[0] || "relay")} >/dev/null 2>&1`;
  const fallback = `echo '[tests] sin resumen: relay no está disponible'; grep -nE ${shellQuote(TEST_OUTPUT_PATTERN)} "$relay_tests_log"`;
  return `if ${disponible}; then ${argv.join(" ")}; else ${fallback}; fi`;
}

// Rewrites `<command>` so the full output lands in `logFile` while the
// harness sees the dev's own filter plus the core summary; the exit code
// stays the test runner's, so red still looks red.
export function wrapTestCommand(command, logFile, opciones = {}) {
  const plan = planDeCorrida(command, opciones.runner || []);
  const stages = plan ? plan.stages : [String(command)];
  const log = shellQuote(logFile);
  const dir = shellQuote(dirname(logFile));
  const resumen = resumenCmd({
    relay: opciones.relay || relayArgv(),
    logFile,
    trabajo: opciones.trabajo || ".",
    sesion: opciones.sesion || "unknown",
    registro: opciones.registro || "",
    comando: String(command),
  });
  const cabeza =
    `mkdir -p ${dir}; [ -f ${dir}/.gitignore ] || printf '*\\n' > ${dir}/.gitignore; ` +
    `relay_tests_log=${log}; ` +
    `{ ${stages[0]}; } > "$relay_tests_log" 2>&1; relay_tests_codigo=$?; `;
  if (stages.length > 1) {
    // The dev's filter now reads the complete log, so nothing it trims is lost.
    return (
      `${cabeza}cat "$relay_tests_log" | ${stages.slice(1).join(" | ")}; ` +
      `${resumen}; exit $relay_tests_codigo # ${FULL_LOG_MARKER} ${logFile}`
    );
  }
  return (
    `${cabeza}echo "exit=$relay_tests_codigo (${FULL_LOG_MARKER} $relay_tests_log)"; ` +
    `${resumen}; exit $relay_tests_codigo`
  );
}

// One log per session and worktree, kept inside the worktree so the dev can
// read it; the wrapper makes the directory ignore itself with a nested
// `.gitignore`, so no project has to declare it.
function logFileFor(projectDir, sessionID) {
  const sid = String(sessionID || "unknown").replace(/[^A-Za-z0-9._-]/g, "_");
  return join(projectDir || ".", ".agent-relay", "tests", `${sid}.log`);
}

// Shared pre-tool hook: rewrite dev test commands in place. Fail-open
// (never throws): on any doubt the command runs as the dev wrote it.
export function enforceFilteredTests(root, event, projectDir) {
  try {
    if (event?.tool !== "shell" && event?.tool !== "bash") return;
    if (!devWorktree(projectDir)) return;
    const runner = testsRunner(projectDir);
    const command = event?.input?.command || "";
    if (!isTestCommand(command, runner)) return;
    event.input = {
      ...event.input,
      command: wrapTestCommand(command, logFileFor(projectDir, event.sessionID), {
        runner,
        trabajo: projectDir,
        sesion: event.sessionID || "unknown",
        registro: root ? join(root, ".bloqueos.log") : "",
      }),
    };
  } catch {
    // Fail-open: an unwrapped test run is the status quo, never a block.
  }
}
