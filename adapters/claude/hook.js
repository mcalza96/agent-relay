// Hook PreToolUse de este harness: traduce el payload y delega en las reglas
// compartidas; la política no se copia aquí (R2 en adapters/lib).
import { aplicarReglasCompartidas, enforceStatusSoloStatuspy, logBloqueo } from "../lib/shell_guard.js";
import { isLongCommand } from "../lib/reglas_shell.js";
import { inboxRoot } from "../lib/gestion.js";
import { correrSinFallar, relayArgv } from "../lib/relay.js";

// Lo que depende del harness se pasa como dato: la regla compartida no nombra
// ni la herramienta de subagente ni el campo de background.
const ADAPTACION = { herramientaSubagente: "Agent", campoBackground: "run_in_background" };

function eventoDesdePayload(payload) {
  const nombre = String(payload?.tool_name || "").toLowerCase();
  // LECTURA-ACOTADA: `read` flows through the shared guard so the nucleus
  // verdict applies here exactly like in opencode (shell/bash/edit/write
  // keep their rules; anything else stays untranslated).
  const tool = ["shell", "bash", "edit", "write"].includes(nombre) ? nombre
    : nombre === "read" ? "read"
    : nombre === "agent" ? ADAPTACION.herramientaSubagente : "";
  if (!tool) return null;
  const input = Object.assign({}, payload.tool_input || {});
  // Claude sends `file_path`; the shared guard reads `filePath` (opencode)
  // or `path`: normalize once at the edge, never in the policy.
  if (tool === "read" && input.file_path && !input.filePath) input.filePath = input.file_path;
  if ((tool === "shell" || tool === "bash") && payload.cwd && !input.workdir) input.workdir = payload.cwd;
  return { tool, input, sessionID: payload.session_id || "unknown" };
}

function leerPayload(aplicar) {
  let datos = "";
  process.stdin.on("data", parte => datos += parte).on("end", () => {
    try { aplicar(JSON.parse(datos || "{}")); }
    catch (error) { console.error(String((error && error.message) || error)); process.exit(2); }
  });
}

// El harness cuyo binario abre sesiones con buzón se pasa como dato a la regla compartida.
const BINARIO_PM = "opencode";

// Segundo plano: el adapter solo traduce el evento; `isLongCommand` decide.
// El tool_input se devuelve completo, sin el `workdir` que agregó la traducción.
function _segundoPlano(payload) {
  const e = eventoDesdePayload(payload);
  if (!e || (e.tool !== "bash" && e.tool !== "shell")) return null;
  const cmd = e.input.command || "";
  const campo = ADAPTACION.campoBackground;
  if (e.input[campo] === true || /\bnohup\b/.test(cmd)) return null;
  if (!isLongCommand(cmd, e.input.workdir || "", "claude", "claude")) return null;
  logBloqueo(inboxRoot(e.input.workdir || ""), e.sessionID, cmd, "segundo-plano");
  return { hookSpecificOutput: {
    hookEventName: "PreToolUse", permissionDecision: "allow",
    updatedInput: { ...(payload.tool_input || {}), [campo]: true },
  } };
}

// FILTERED-TESTS (devolución): `aplicarReglasCompartidas` reescribe el
// comando en el evento mutado, pero el hook solo transmitía throws y su
// propio segundo plano: el comando filtrado se perdía. Si el comando
// cambió, viaja en `hookSpecificOutput.updatedInput.command`; con segundo
// plano se combinan (el fondo corre sobre el comando ya filtrado).
export function salidaTrasReglas(payload, e) {
  const original = payload?.tool_input?.command;
  const filtrado = e?.input?.command;
  const reescrito = (e?.tool === "bash" || e?.tool === "shell") &&
    typeof filtrado === "string" && filtrado !== original ? filtrado : null;
  const efectivo = reescrito === null ? payload
    : { ...payload, tool_input: { ...(payload.tool_input || {}), command: reescrito } };
  const fondo = _segundoPlano(efectivo);
  if (fondo) return fondo;
  if (reescrito === null) return null;
  return { hookSpecificOutput: {
    hookEventName: "PreToolUse", permissionDecision: "allow",
    updatedInput: { ...(payload.tool_input || {}), command: reescrito },
  } };
}

// Tubería completa sin E/S: traduce, aplica las reglas compartidas sobre el
// evento y combina la salida (lo que el guard imprime por stdout).
export function procesar(payload) {
  const e = eventoDesdePayload(payload);
  if (!e) return null;
  const dir = payload.cwd || e.input.workdir || "";
  aplicarReglasCompartidas(inboxRoot(dir), e, dir, BINARIO_PM, ADAPTACION);
  return salidaTrasReglas(payload, e);
}

// ESTADO-POR-HOOKS: the agent reports its own state to the core through
// `relay borde`, the one channel. The claude events map to the core's
// words here, in the adapter; the core names no event. `$PPID` of the
// hook's shell (passed as AGENT_RELAY_HOOK_PID) is the claude process
// itself, so the core can tell the report's process from a later one.
const ESTADO_POR_EVENTO = {
  sessionstart: "working",
  userpromptsubmit: "working",
  stop: "idle",
  stopfailure: "idle",
  // The session is over: a terminal fact. It does not depend on the pid
  // because with `--bg` the hook's `$PPID` may be the supervisor, which
  // outlives claude.
  sessionend: "ended",
};

// Why the turn failed, in claude's words: on `StopFailure` its last message
// is the error text, and `error` only names its class. One line: it travels
// in a mailbox notice.
function motivoDelFallo(payload) {
  const texto = [payload.last_assistant_message, payload.error_details, payload.error]
    .find(t => typeof t === "string" && t.trim());
  // A leading dash would read as a flag and the whole report be refused.
  const linea = (texto || "").replace(/\s+/g, " ").replace(/^[\s-]+/, "").trim();
  return linea.slice(0, 300) || "unknown error";
}

// argv of the report, or null: outside a relay launch (no
// AGENT_RELAY_AGENTE, P5 guard) the hook does nothing at all.
export function pedidoReporte(payload, env = process.env) {
  if (!env.AGENT_RELAY_AGENTE) return null;
  const evento = String(payload?.hook_event_name || "").toLowerCase();
  const estado = ESTADO_POR_EVENTO[evento];
  const sesion = payload?.session_id;
  if (!estado || !sesion) return null;
  const argv = [
    ...relayArgv(env),
    "borde", inboxRoot(payload.cwd || ""), "--sesion", sesion, "--estado", estado,
  ];
  const pid = Number.parseInt(env.AGENT_RELAY_HOOK_PID || "", 10);
  if (pid > 1) argv.push("--pid", String(pid));
  if (evento === "stopfailure") argv.push("--fallo", motivoDelFallo(payload));
  return argv;
}

export function crear() {
  const estado = () => leerPayload(payload => {
    const e = eventoDesdePayload(payload);
    if (e) enforceStatusSoloStatuspy(inboxRoot(e.input.workdir || ""), e);
  });
  const guard = () => leerPayload(payload => {
    const salida = procesar(payload);
    if (salida) console.log(JSON.stringify(salida));
  });
  // Fail-open, unlike the guard: exit 2 on `Stop` would keep the turn going.
  const reporte = () => {
    let datos = "";
    process.stdin.on("data", parte => datos += parte).on("end", () => {
      try { correrSinFallar(pedidoReporte(JSON.parse(datos || "{}"))); } catch {}
    });
  };
  return { id: "agent-relay.hook", traducir: eventoDesdePayload, estado, guard, reporte, segundoPlano: _segundoPlano };
}

export default crear();
