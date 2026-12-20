// Hook PreToolUse de grok (xAI CLI): traduce el payload camelCase de grok
// (`toolName`/`toolInput`/`sessionId`) al evento común y delega la política en
// adapters/lib. La respuesta va en el formato de Claude que grok acepta
// (`hookSpecificOutput.permissionDecision` / `updatedInput`); un bloqueo sale
// por exit 2, el mismo deny que grok documenta (10-hooks.md).
import { aplicarReglasCompartidas } from "../lib/shell_guard.js";
import { correrSinFallar, relayArgv } from "../lib/relay.js";
import { devWorktree, inboxRoot } from "../lib/gestion.js";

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

// grok solo carga hooks de archivos (`~/.grok/hooks/*.json`): `GROK_CONFIG`
// descarta los hooks. El archivo es global, así que el guard actúa solo en una
// sesión de relay (buzón en el entorno o cwd en un worktree de dev); las
// sesiones propias del dueño pasan intactas.
export function sesionRelay(dir, env = process.env) {
  return Boolean(env.AGENT_RELAY_BUZON) || Boolean(dir && devWorktree(dir));
}

// Tubería sin E/S: traduce, aplica las reglas compartidas sobre el evento y
// devuelve el evento resultante (lo que la política dejó en él).
export function procesarEvento(payload, env = process.env) {
  const e = eventoDesdePayload(payload);
  if (!e) return null;
  const dir = payload.cwd || e.input.workdir || "";
  if (!sesionRelay(dir, env)) return null;
  aplicarReglasCompartidas(inboxRoot(dir), e, dir, "grok", ADAPTACION);
  return e;
}

// Tubería completa sin E/S: lo que el guard imprime por stdout.
export function procesar(payload, env = process.env) {
  const e = procesarEvento(payload, env);
  if (!e) return null;
  return salidaTrasReglas(payload, e);
}

// DESPERTAR-EN-BORDE: el `Stop` de grok es el borde de inactividad. El núcleo
// decide y entrega lo pendiente; este hook solo informa la inactividad de una
// sesión de relay. Fail-open: un fallo nunca frena el cierre del turno.
export function esParada(payload) {
  const evento = String(payload?.hook_event_name || payload?.hookEventName || "").toLowerCase();
  return evento === "stop";
}

// El ejecutable del núcleo vive en adapters/lib (un solo dueño); se
// re-exporta para los tests de este adapter.
export { relayArgv };

// argv del borde, o null cuando el evento no lo pide (no es Stop, no es una
// sesión de relay o no hay id de sesión). `AGENT_RELAY_HOOK_PID` is the
// grok process that spawned this hook (`$PPID`, set by the Stop entry):
// the core stores it with its start time so the report names its process.
export function pedidoBorde(payload, env = process.env) {
  if (!esParada(payload)) return null;
  const dir = payload.cwd || "";
  if (!sesionRelay(dir, env)) return null;
  const sesion = payload.session_id || payload.sessionId || env.GROK_SESSION_ID;
  if (!sesion) return null;
  const argv = [
    ...relayArgv(env),
    "borde", inboxRoot(dir), "--sesion", sesion, "--estado", "idle",
  ];
  const pid = Number.parseInt(env.AGENT_RELAY_HOOK_PID || "", 10);
  if (pid > 1) argv.push("--pid", String(pid));
  return argv;
}

function borde(payload) {
  correrSinFallar(pedidoBorde(payload));
}

export function crear() {
  const guard = () => leerPayload(payload => {
    if (esParada(payload)) return borde(payload);
    const salida = procesar(payload);
    if (salida) console.log(JSON.stringify(salida));
  });
  return { id: "scrum-kanban-agents.grok.hook", traducir: eventoDesdePayload, guard };
}

export default crear();
