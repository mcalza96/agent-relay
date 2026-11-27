// Hook PreToolUse de este harness: traduce el payload y delega en las reglas
// compartidas; la política no se copia aquí (R2 en adapters/lib).
import { aplicarReglasCompartidas, enforceStatusSoloStatuspy } from "../lib/shell_guard.js";
import { inboxRoot } from "../lib/gestion.js";

function eventoDesdePayload(payload) {
  const nombre = String(payload?.tool_name || "").toLowerCase();
  const tool = ["shell", "bash", "edit", "write"].includes(nombre) ? nombre : "";
  if (!tool) return null;
  const input = Object.assign({}, payload.tool_input || {});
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

// El binario que lanza un PM se pasa como dato a la regla compartida.
const BINARIO_PM = "opencode";

export function crear() {
  const estado = () => leerPayload(payload => {
    const e = eventoDesdePayload(payload);
    if (e) enforceStatusSoloStatuspy(inboxRoot(e.input.workdir || ""), e);
  });
  const guard = () => leerPayload(payload => {
    const e = eventoDesdePayload(payload);
    if (!e) return;
    const dir = payload.cwd || e.input.workdir || "";
    aplicarReglasCompartidas(inboxRoot(dir), e, dir, BINARIO_PM);
  });
  return { id: "scrum-kanban-agents.hook", traducir: eventoDesdePayload, estado, guard };
}

export default crear();
