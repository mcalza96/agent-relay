// Hook PreToolUse de grok (xAI CLI): traduce el payload camelCase de grok
// (`toolName`/`toolInput`/`sessionId`) al evento común y delega la política en
// adapters/lib. La respuesta va en el formato de Claude que grok acepta
// (`hookSpecificOutput.permissionDecision` / `updatedInput`); un bloqueo sale
// por exit 2, el mismo deny que grok documenta (10-hooks.md).
import { aplicarReglasCompartidas } from "../lib/shell_guard.js";
import { inboxRoot } from "../lib/gestion.js";

// Lo que depende del harness se pasa como dato. grok nombra su subagente
// `task`; el alias genérico `subagent` es el que leen las reglas compartidas.
const ADAPTACION = { herramientaSubagente: "", campoBackground: "" };

// Nombres nativos de grok -> herramientas del evento común (10-hooks.md,
// «Tool Name Aliases»): la shell es `run_terminal_command`, leer `read_file`,
// editar `search_replace`.
const HERRAMIENTAS = {
  run_terminal_command: "bash",
  bash: "bash",
  shell: "bash",
  read_file: "read",
  read: "read",
  search_replace: "edit",
  edit: "edit",
  write: "write",
  task: "subagent",
  agent: "subagent",
};

export function eventoDesdePayload(payload) {
  const nombre = String(payload?.toolName || "").toLowerCase();
  const tool = HERRAMIENTAS[nombre];
  if (!tool) return null;
  const input = Object.assign({}, payload.toolInput || {});
  // grok manda `cwd` en el evento y la ruta como `file_path`/`path`: se
  // normaliza una vez en el borde, nunca en la política.
  if (payload.cwd && !input.workdir) input.workdir = payload.cwd;
  if (input.file_path && !input.filePath) input.filePath = input.file_path;
  if (input.path && !input.filePath && (tool === "read" || tool === "edit" || tool === "write")) {
    input.filePath = input.path;
  }
  return { tool, input, sessionID: payload.sessionId || payload.session_id || "unknown" };
}

function leerPayload(aplicar) {
  let datos = "";
  process.stdin.on("data", parte => datos += parte).on("end", () => {
    try { aplicar(JSON.parse(datos || "{}")); }
    catch (error) { console.error(String((error && error.message) || error)); process.exit(2); }
  });
}

// FILTERED-TESTS: `aplicarReglasCompartidas` reescribe el comando en el evento
// mutado; si cambió, viaja en `hookSpecificOutput.updatedInput.command` para
// que el harness corra el comando filtrado y no el original.
export function salidaTrasReglas(payload, e) {
  if (!e || e.tool !== "bash") return null;
  const original = payload?.toolInput?.command;
  const filtrado = e.input?.command;
  if (typeof filtrado !== "string" || filtrado === original) return null;
  return { hookSpecificOutput: {
    hookEventName: "PreToolUse", permissionDecision: "allow",
    updatedInput: { ...(payload.toolInput || {}), command: filtrado },
  } };
}

// Tubería sin E/S: traduce, aplica las reglas compartidas sobre el evento y
// devuelve el evento resultante (lo que la política dejó en él).
export function procesarEvento(payload) {
  const e = eventoDesdePayload(payload);
  if (!e) return null;
  const dir = payload.cwd || e.input.workdir || "";
  aplicarReglasCompartidas(inboxRoot(dir), e, dir, "grok", ADAPTACION);
  return e;
}

// Tubería completa sin E/S: lo que el guard imprime por stdout.
export function procesar(payload) {
  const e = procesarEvento(payload);
  if (!e) return null;
  return salidaTrasReglas(payload, e);
}

export function crear() {
  const guard = () => leerPayload(payload => {
    const salida = procesar(payload);
    if (salida) console.log(JSON.stringify(salida));
  });
  return { id: "scrum-kanban-agents.grok.hook", traducir: eventoDesdePayload, guard };
}

export default crear();
