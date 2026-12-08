// Ningún agente duerme en un loop, mata procesos que no lanzó ni pisa el árbol compartido.
// Plugin opencode v2: traduce el evento y delega la política en adapters/lib.
// Todas las reglas de shell viven en `aplicarReglasCompartidas`; aquí solo
// queda el segundo plano, que se escribe con el campo de este harness.
// Cada rechazo deja línea en inbox/.bloqueos.log (fecha, sesión, comando, regla).
// Errores del plugin dejan pasar el comando y lo anotan.
import { appendFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { raizGestion } from "../lib/gestion.js";
import { aplicarReglasCompartidas, logBloqueo, rolPregunta as rolPreguntaRegla, setHuellaRelevada } from "../lib/shell_guard.js";
import { isLongCommand } from "../lib/reglas_shell.js";

// Lo que depende del harness es dato de la traducción, no de la regla.
const ADAPTACION = { herramientaSubagente: "task", campoBackground: "background" };

// memoria de PIDs lanzados por sesión (la llena execute.after)
const launchedBySession = new Map(); // sessionID -> Set(pid)
ADAPTACION.pidsLanzados = launchedBySession;

// SESION-RELEVADA cache: per-session fingerprint for this harness. Stat on
// the registry (never read: the verdict always comes from `inbox relevada`),
// mailbox names, the v2 row and indexed transcript counters. Two stats plus
// indexed reads (~ms); any doubt means no fingerprint and the query runs as
// before. Harness specifics live here, never in the shared guard.
let _DbSync;
function huellaRelevada(root, sessionID) {
  let registry;
  try {
    const reg = statSync(join(root, ".pm-sessions.json"));
    registry = `${reg.mtimeMs}:${reg.size}`;
  } catch (e) {
    if (e?.code !== "ENOENT") return null;
    registry = "no-registry";
  }
  const boxes = readdirSync(root).filter(n => n.endsWith(".md")).sort().join(",");
  const dbPath = (process.env.OPENCODE_DB || "").trim() ||
    join(homedir(), ".local", "share", "opencode", "opencode.db");
  const st = statSync(dbPath);
  if (_DbSync === undefined) {
    try {
      _DbSync = createRequire(import.meta.url)("node:sqlite").DatabaseSync;
    } catch {
      _DbSync = null;
    }
  }
  if (!_DbSync) return null;
  const db = new _DbSync(dbPath, { readOnly: true });
  try {
    const row = db.prepare("select parent_id, title, directory, time_archived from session_v2 where id = ?").get(sessionID);
    const agg = db.prepare("select count(*) as n, max(time_created) as mx from session_message where session_id = ?").get(sessionID);
    if (!agg) return null;
    return [registry, boxes, st.mtimeMs, st.size,
      JSON.stringify(row ?? null), agg.n, agg.mx].join("|");
  } finally {
    db.close();
  }
}
setHuellaRelevada(huellaRelevada);

function inboxRootFrom(ctx, project) {
  // Gestion-aware: inbox vive en raizGestion(repo)/inbox
  function gestionInbox(dir) {
    try { return join(raizGestion(dir), "inbox"); } catch { return join(dir, "inbox"); }
  }
  // Usa la ubicación de la sesión; la entrada instalada entrega el proyecto como respaldo.
  try {
    if (ctx && ctx.location && ctx.location.directory) {
      const cand = gestionInbox(ctx.location.directory);
      if (existsSync(cand)) return cand;
      // también prueba worktree
      if (ctx.location.worktree) {
        const cand2 = gestionInbox(ctx.location.worktree);
        if (existsSync(cand2)) return cand2;
      }
      return cand;
    }
  } catch {}
  // Respaldo explícito del proyecto, independiente de dónde se instala la skill.
  try {
    const r = gestionInbox(project);
    if (existsSync(r)) return r;
    return r;
  } catch {
    return resolve("inbox");
  }
}

function logError(root, sessionID, cmd, err) {
  try {
    if (!existsSync(root)) return; // never create a mailbox folder
    const logPath = join(root, ".bloqueos.log");
    const fecha = new Date().toISOString();
    const recortado = String(cmd).slice(0, 120).replace(/\n/g, " ");
    const msg = String(err).slice(0, 80).replace(/\n/g, " ");
    appendFileSync(logPath, `${fecha} ${sessionID} "${recortado}" error-plugin ${msg}\n`, "utf8");
  } catch {}
}

export function crear(project) {
return {
  id: "scrum-kanban-agents.guard",
  setup: async (ctx) => {
    const inboxRoot = inboxRootFrom(ctx, project);
    const projectDir = (ctx.location && ctx.location.directory) || project;

    await ctx.tool.hook("execute.before", async (event) => {
      try {
        aplicarReglasCompartidas(inboxRoot, event, projectDir, "opencode", ADAPTACION);
        if (event.tool !== "shell" && event.tool !== "bash") return;
        const cmd = (event.input && event.input.command) || "";
        if (!cmd) return;
        const sessionID = event.sessionID || "unknown";
        const campo = ADAPTACION.campoBackground;
        // Si otra regla lo bloquea, el throw de arriba gana; si no, corre sin bloquear al agente.
        // SEGUNDO-PLANO-FP: con el workdir los ayudantes relativos resuelven a su copia.
        if (!event.input[campo] && isLongCommand(cmd, event.input.workdir || projectDir, "opencode", "opencode")) {
          event.input = { ...event.input, [campo]: true };
          logBloqueo(inboxRoot, sessionID, cmd, "segundo-plano");
        }
        return;
      } catch (e) {
        // si el error es nuestro bloque (throw), se propaga para bloquear; si es error interno, deja pasar
        if (e && e.message && e.message.startsWith("bloqueado:")) throw e;
        try {
          const cmd = (event.input && event.input.command) || "";
          const sessionID = event.sessionID || "unknown";
          logError(inboxRootFrom(ctx, project), sessionID, cmd, e);
        } catch {}
        // no bloquea
      }
    });

    // hook después de ejecutar para capturar PIDs lanzados en segundo plano
    await ctx.tool.hook("execute.after", async (event) => {
      try {
        if (event.tool !== "shell" && event.tool !== "bash") return;
        const cmd = (event.input && event.input.command) || "";
        const sessionID = event.sessionID || "unknown";
        // SEGUNDO-PLANO-HUECO inverso, devolución 2 (M-337, 2026-11-20):
        // opencode separa el job en segundo plano (ya no desciende de la
        // sesión), así que kill-ajeno lo bloqueaba aunque fuera propio. La
        // autorización usa solo metadatos del lanzador, nunca el texto de
        // salida: un proceso puede imprimir `PID: <víctima>` y lograr que se
        // registre como propio. Sin metadata.pid no hay evidencia fiable.
        const res = event.result || {};
        const md = res.metadata || {};
        const outObj = res.output || {};
        const pidMd = md.pid !== undefined ? md.pid : outObj.pid;
        const notice = Array.isArray(res.content)
          ? res.content.map((p) => (p && p.text) || "").join("\n")
          : String((res.content && res.content[0] && res.content[0].text) || "");
        if ((event.input && event.input[ADAPTACION.campoBackground] === true) || /moved to the background/i.test(notice)) {
          const pidStr = pidMd === null || pidMd === undefined ? "" : String(pidMd);
          if (/^\d+$/.test(pidStr)) {
            let set = launchedBySession.get(sessionID);
            if (!set) { set = new Set(); launchedBySession.set(sessionID, set); }
            set.add(pidStr);
            return;
          }
          // sin PID del lanzador no hay nada fiable que registrar: sigue el camino viejo
        }
        // camino viejo `... & echo $!` (sin cambios, fuera del alcance M-337/M-329)
        const out = (res.output && res.output.output) || "";
        const combined = String(out) + "\n" + String(notice);
        if (!cmd.includes("&")) return;
        // si el comando fue `... & echo $!` el PID aparece en la salida
        if (/echo\s+\$\!/.test(cmd)) {
          const m = combined.match(/\b(\d{4,7})\b/);
          if (m) {
            let set = launchedBySession.get(sessionID);
            if (!set) { set = new Set(); launchedBySession.set(sessionID, set); }
            set.add(m[1]);
            // también guarda todos los números que parezcan PID
            for (const mm of combined.matchAll(/\b(\d{4,7})\b/g)) set.add(mm[1]);
          }
        } else if (cmd.trim().endsWith("&")) {
          // background sin echo, intenta capturar via ps? no fiable
        }
      } catch {}
    });
  },
};

}

export default crear(process.cwd());

// Aliases de nombres anteriores: los tests que importan esta ruta viven fuera de este ticket.
export const createGuard = crear;
export const rolPregunta = rolPreguntaRegla;
