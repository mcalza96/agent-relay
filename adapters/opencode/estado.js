// ESTADO-POR-HOOKS: the agent reports its own state to the core through
// `relay borde`, the one channel. The opencode events map to the core's
// words here, in the adapter; the core names no event. Outside a relay
// launch (no AGENT_RELAY_AGENTE, P5 guard) nothing is reported at all: the
// owner's own sessions are left alone.
import { fileURLToPath } from "node:url";
import { inboxRoot } from "../lib/gestion.js";
import { correrSinFallar, relayCmdPara } from "../lib/relay.js";

const BIN = fileURLToPath(new URL("../../bin/relay", import.meta.url));

// The state a `session.status` payload names. The SDK's SessionStatus is a
// union of `{type: "idle"}`, `{type: "busy"}` and `{type: "retry", ...}`;
// a plain string is accepted too so an older shape never goes unreported.
// `retry` is still a held turn: the agent will run it again.
export function estadoDeStatus(status) {
  const tipo = typeof status === "string" ? status : status?.type;
  if (tipo === "idle") return "idle";
  if (tipo === "busy" || tipo === "retry") return "working";
  return null;
}

// argv of the report, or null: outside a relay launch the hook does
// nothing. `pid` is this process, the opencode CLI the launcher started,
// so the core can tell the report's process from a later one.
export function pedidoEstado(project, sesion, estado, env = process.env, pid = process.pid) {
  if (!env.AGENT_RELAY_AGENTE) return null;
  if (!sesion || !estado) return null;
  const argv = relayCmdPara(
    project, env.RELAY_PY || BIN, "borde", inboxRoot(project),
    "--sesion", sesion, "--estado", estado,
  );
  if (pid > 1) argv.push("--pid", String(pid));
  return argv;
}

export function crear(project) {
  // One report per change: status repeats the same state many times.
  const ultimo = new Map();
  const informe = (sesion, estado) => {
    if (!sesion || !estado || ultimo.get(sesion) === estado) return;
    ultimo.set(sesion, estado);
    correrSinFallar(pedidoEstado(project, sesion, estado));
  };
  return {
    id: "scrum-kanban-agents.estado",
    setup: async (api) => {
      // A hook name this SDK does not carry is skipped, never fatal: the
      // plugin must not break a turn over its own bookkeeping.
      const enganchar = async (nombre, fn) => {
        try { await api.session.hook(nombre, fn); } catch {}
      };
      await enganchar("status", req => informe(req?.sessionID, estadoDeStatus(req?.status)));
      // `experimental.idle` is the SDK name of the idle event (the
      // event-stream `session.idle` never fires as a hook); both are
      // registered and the dedupe keeps it to one call.
      await enganchar("experimental.idle", req => informe(req?.sessionID, "idle"));
      await enganchar("idle", req => informe(req?.sessionID, "idle"));
      await enganchar("error", req => informe(req?.sessionID, "idle"));
    },
  };
}

export default crear(process.cwd());
