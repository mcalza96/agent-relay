// Hook PreToolUse de Codex: traduce el evento y delega la política en adapters/lib.
// El binario 0.171.0 reescribe solo el campo `command` del exec_command (no
// acepta un flag de background), así que el segundo plano se codifica en el
// propio comando: `nohup … > log 2>&1 &`. No se instala: STOP del dueño.
import { tmpdir } from "node:os";
import { join } from "node:path";
import { aplicarReglasCompartidas, logBloqueo } from "../lib/shell_guard.js";
import { isLongCommand } from "../lib/reglas_shell.js";
import { inboxRoot } from "../lib/gestion.js";

const BINARIO_PM = "codex";
// Codex no tiene herramienta de subagente ni campo de background: el fondo se
// codifica en el propio comando, así que los datos que llegan a la regla son vacíos.
const ADAPTACION = { herramientaSubagente: "", campoBackground: "" };

function eventoDesdePayload(payload) {
  const nombre = String(payload?.tool_name || "").toLowerCase();
  // LECTURA-ACOTADA: translate `read` like the other harnesses so the
  // shared guard applies the nucleus verdict (the codex guard is pending,
  // GUARD-CODEX, but the translation is already the common one).
  if (nombre === "read") {
    const input = Object.assign({}, payload.tool_input || {});
    if (input.file_path && !input.filePath) input.filePath = input.file_path;
    if (payload.cwd && !input.workdir) input.workdir = payload.cwd;
    return { tool: "read", input, sessionID: payload.session_id || "unknown" };
  }
  if (nombre !== "bash" && nombre !== "shell") return null;
  const input = Object.assign({}, payload.tool_input || {});
  if (payload.cwd && !input.workdir) input.workdir = payload.cwd;
  return { tool: "bash", input, sessionID: payload.session_id || "unknown" };
}

function comillas(value) {
  return "'" + String(value).replace(/'/g, "'\\''") + "'";
}

function leerPayload(aplicar) {
  let datos = "";
  process.stdin.on("data", parte => datos += parte).on("end", () => {
    try { aplicar(JSON.parse(datos || "{}")); }
    catch (error) { console.error(String((error && error.message) || error)); process.exit(2); }
  });
}

// La política es una sola: isLongCommand. El adapter decide cómo traducirla
// al contrato de Codex (updatedInput.command) y registra el mismo `segundo-plano`.
function _segundoPlano(payload) {
  const e = eventoDesdePayload(payload);
  if (!e) return null;
  const cmd = e.input.command || "";
  if (e.input.run_in_background === true || /\bnohup\b/.test(cmd)) return null; // ya está en background
  if (!isLongCommand(cmd, e.input.workdir || "", "codex", "codex")) return null;
  const dir = e.input.workdir || "";
  logBloqueo(inboxRoot(dir), e.sessionID, cmd, "segundo-plano");
  const sid = String(e.sessionID).replace(/[^A-Za-z0-9._-]/g, "_");
  const log = join(tmpdir(), `segundo-plano-${sid}.log`);
  return { hookSpecificOutput: {
    hookEventName: "PreToolUse", permissionDecision: "allow",
    updatedInput: { command: `nohup sh -c ${comillas(cmd)} > ${comillas(log)} 2>&1 &` },
    additionalContext: `segundo-plano: la salida queda en ${log}; lee el log con tail -f.`,
  } };
}

// FILTERED-TESTS (devolución): `aplicarReglasCompartidas` reescribe el
// comando en el evento mutado, pero el hook solo transmitía throws y su
// propio segundo plano: el comando filtrado se perdía. Si el comando
// cambió, viaja en `hookSpecificOutput.updatedInput.command`; con segundo
// plano se combinan (el fondo envuelve el comando ya filtrado).
export function salidaTrasReglas(payload, e) {
  const original = payload?.tool_input?.command;
  const filtrado = e?.input?.command;
  const reescrito = e?.tool === "bash" &&
    typeof filtrado === "string" && filtrado !== original ? filtrado : null;
  const efectivo = reescrito === null ? payload
    : { ...payload, tool_input: { ...(payload.tool_input || {}), command: reescrito } };
  const fondo = _segundoPlano(efectivo);
  if (fondo) return fondo;
  if (reescrito === null) return null;
  return { hookSpecificOutput: {
    hookEventName: "PreToolUse", permissionDecision: "allow",
    updatedInput: { command: reescrito },
  } };
}

// Tubería completa sin E/S: traduce, aplica las reglas compartidas sobre el
// evento y combina la salida (lo que el guard imprime por stdout).
export function procesar(payload) {
  const e = eventoDesdePayload(payload);
  if (!e) return null;
  const dir = e.input.workdir || "";
  aplicarReglasCompartidas(inboxRoot(dir), e, dir, BINARIO_PM, ADAPTACION);
  return salidaTrasReglas(payload, e);
}

export function crear() {
  const guard = () => leerPayload(payload => {
    const salida = procesar(payload);
    if (salida) console.log(JSON.stringify(salida));
  });
  return { id: "scrum-kanban-agents.codex.hook", traducir: eventoDesdePayload, guard, segundoPlano: _segundoPlano };
}

export default crear();
