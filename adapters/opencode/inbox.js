// opencode (v2) plugin: every PM turn starts with its own unread messages from inbox/.
// Install: scripts/install.py creates an entrypoint; this implementation stays in the skill.
//
// It appends `relay inbox pending --titulo <título> --sesion <id>` to the user's message right
// before the model call. Python resuelve la identidad en buzon_propio(): AGENT_RELAY_BUZON,
// el último buzón que esa sesión leyó con `relay inbox read`, o el título si nombra un buzón
// exacto; sin identidad conocida no imprime nada, así ninguna sesión ve buzones ajenos. The line is
// not stored in the session, so it neither grows the history nor shows up after it was acked.
// Dev sessions (subagents, with a parentID) never get it. Any failure is ignored: a plugin must
// never block a turn. After every `opencode upgrade`, run scripts/opencode_inbox_smoke.sh.
//
// El plugin ya no lanza devs (PLUGIN-NO-LANZA): un solo lanzador por máquina, en el
// núcleo (`scripts/`). Aquí queda, hasta REAP-EN-FONDO, el disparo del reap. El despertar por correo nuevo lo lanza `inbox.send`
// (DESPERTAR-POR-EVENTO), sin watcher; `wake.py --reap` decide el liderazgo en Python.
import { execFileSync, spawn } from "node:child_process";
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { devWorktree, raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";

// Prueba de vida con una sola regla (PID-ZOMBIE / M-3112): la señal 0 tiene
// éxito con un zombie, así que se descarta con `ps -o stat=` (empieza con Z).
// EPERM cuenta como vivo; sin `ps` se asume vivo (fail-safe). Igual que pid_vivo.py.
export function pidVivo(pid) {
  if (pid === process.pid) return true;
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); }
  catch (e) { return e?.code === "EPERM"; } // sin permiso pero vivo
  let estado;
  try {
    estado = execFileSync("ps", ["-o", "stat=", "-p", String(pid)],
                          { encoding: "utf8", timeout: 5000 }).trim();
  } catch { return true; } // sin ps no declaramos muerto a nadie
  return !estado.startsWith("Z");
}

// COSTO-FONDO: medición única de las tareas de fondo. Cada tick del líder
// agrega una línea a <gestion>/.sesiones/costo-fondo.jsonl (tarea, inicio en
// s, duración en ms, resultado, ppid); `scripts/costo_fondo.py resumen` lo
// resume por tarea. Best-effort: nunca bloquea el plugin.
const REAP_INTERVALO_S = 600; // = umbrales.reap_intervalo_s (test_costo_fondo lo fija)
export function debeCorrerReap(buzon) {
  // La pasada que se va a omitir no arranca Python: la misma regla que
  // `wake._reap_debe_correr`, leída aquí antes de lanzar el proceso.
  try {
    const txt = readFileSync(join(dirname(buzon), ".sesiones", "reap.jsonl"), "utf8");
    const lineas = txt.trim().split("\n");
    for (let i = lineas.length - 1; i >= 0; i--) {
      let f;
      try { f = JSON.parse(lineas[i]); } catch { continue; }
      if (f && f.buzon === buzon && typeof f.ts === "number") {
        return Date.now() / 1000 - f.ts >= REAP_INTERVALO_S;
      }
    }
  } catch {}
  return true; // sin fila: el reap corre (disponibilidad manda)
}

// COSTO-FONDO-TOPE: una pasada con resultado `omitido…` no toca el disco
// en el acto: se agrega en la memoria del proceso del plugin por
// (minuto, tarea, resultado) y al cambiar de minuto (y al salir) se emite
// UNA fila con `n` (la omisión solitaria guarda la forma de siempre, sin
// `n`, que `resumen` cuenta como 1). Solo `appendFileSync`: nunca se lee
// ni se reescribe el archivo, así un append ajeno (despertar, carga, reap)
// no se puede perder y cada omitido ya no relee el archivo entero. El JS
// escribe y nunca recorta: el recorte de la siguiente pasada Python (cada
// minuto vía `carga.registrar` del tick líder) lo cubre.
const _ticksPendientes = new Map();
function _claveTick(destino, minuto, tarea, resultado) {
  return destino + "\0" + minuto + "\0" + tarea + "\0" + resultado;
}
function _descargarTick(clave) {
  const p = _ticksPendientes.get(clave);
  if (!p) return;
  _ticksPendientes.delete(clave);
  try {
    if (p.n > 1) p.fila.n = p.n;
    appendFileSync(p.destino, JSON.stringify(p.fila) + "\n");
  } catch {}
}
function _descargarTicks(destino) {
  for (const clave of [..._ticksPendientes.keys()]) {
    if (destino === undefined || _ticksPendientes.get(clave).destino === destino)
      _descargarTick(clave);
  }
}
try {
  process.on("exit", () => _descargarTicks());
} catch {}
export function anotarTick(buzon, t0, resultado) {
  try {
    const cpu0 = process.cpuUsage();
    // COSTO-RECURSOS: la fila del tick trae `cpu_ms` (usuario+sistema del
    // proceso en el intervalo antes/después, en ms). Todo el bloque es
    // best-effort: cualquier falla no escribe y nunca bloquea el plugin.
    const cpuMs = (a) => {
      const b = process.cpuUsage();
      return Math.round(((b.user - a.user + b.system - a.system) / 1000) * 1000) / 1000;
    };
    const destino = join(dirname(buzon), ".sesiones", "costo-fondo.jsonl");
    // Sin mkdir: el plugin nunca crea carpetas (lo fija
    // test_buzon_huerfano); en producción .sesiones ya existe (la crea el
    // lado Python) y si no, el append falla en silencio (best-effort).
    const tarea = "tick";
    const fila = { tarea, inicio_s: t0 / 1000,
      duracion_ms: Date.now() - t0, resultado, ppid: process.ppid,
      cpu_ms: cpuMs(cpu0) };
    if (!String(resultado).startsWith("omitido")) {
      _descargarTicks(destino); // lo pendiente es anterior: se emite primero
      try { appendFileSync(destino, JSON.stringify(fila) + "\n"); } catch {}
      return;
    }
    const clave = _claveTick(destino, Math.floor(fila.inicio_s / 60),
                             tarea, resultado);
    const previo = _ticksPendientes.get(clave);
    if (previo) {
      previo.n += 1;
      previo.fila.duracion_ms += fila.duracion_ms;
      if (typeof fila.cpu_ms === "number") {
        previo.fila.cpu_ms = Math.round(((previo.fila.cpu_ms || 0) + fila.cpu_ms) * 1000) / 1000;
      }
      return;
    }
    // Cubeta nueva (cambió el minuto o la clave): lo pendiente se emite
    // con un append por cubeta antes de abrir la nueva.
    _descargarTicks(destino);
    _ticksPendientes.set(clave, { destino, fila, n: 1 });
  } catch {}
}

export function createInbox(PROJECT) {
// The mailbox is read from .scrum.toml on every use, never once at load: the service outlives a
// move of the mailbox, and on 2026-11-05 a path fixed at 11:55 kept writing to the old folder and
// recreated it every minute after .scrum.toml changed at 12:54, while nobody watched the new one.
const root = () => join(raizGestion(PROJECT), "inbox");
const SCRIPTS = dirname(fileURLToPath(new URL("../../scripts/relay.py", import.meta.url)));
const RELAY = process.env.RELAY_PY || join(SCRIPTS, "relay.py");
// El único spawn que queda es el reap (hasta REAP-EN-FONDO): el núcleo Python
// revalida el liderazgo con `barrido_lider.soy_lider`. Ningún lanzamiento.
const LIDER_ENV = "AGENT_RELAY_LIDER_PID";
function run(cmd, ...args) {
  if (!existsSync(root())) return; // a stale mailbox: never recreate it
  try { spawn(cmd, args, { detached: true, stdio: "ignore",
    env: { ...process.env, [LIDER_ENV]: String(process.pid) } }).unref(); } catch {}
}

function pending(title, sessionID) {
  try {
    const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "inbox", "pending", root());
    if (title) args.push("--titulo", title); // la regla «existe un buzón con ese nombre» vive en Python
    if (sessionID) args.push("--sesion", sessionID); // la identidad por sesión vive en Python (buzon_propio)
    return execFileSync(cmd, args, { encoding: "utf8", timeout: 3000 }).trim();
  } catch {
    return "";
  }
}

return {
  id: "scrum-kanban-agents.inbox",
  setup: async (api) => {
    // DESPERTAR-POR-EVENTO: sin watcher del buzón; el envío lanza el despertar.
    setInterval(() => {
      const t0 = Date.now();
      const buz = root();
      if (!existsSync(buz)) return;
      try {
        // REAP-COSTO: PROJECT es la instancia que reporta, a veces un worktree de dev.
        // scrum-dev.json de ese gitdir declara el checkout principal; el reap
        // debe mirar los commits de ESE repo, no los del worktree.
        // COSTO-FONDO: la pasada que se va a omitir no arranca Python: con el
        // intervalo sin vencer no se lanza `despertar --reap` (ningún proceso).
        // REAP-EN-FONDO moverá el reap al fondo; hasta entonces `wake.py --reap`
        // decide el liderazgo en Python (`barrido_lider.soy_lider`).
        if (!debeCorrerReap(buz)) { anotarTick(buz, t0, "hizo: reap-omitido-intervalo"); return; }
        const repoReap = devWorktree(PROJECT)?.project || PROJECT;
        const [cmd, ...args] = relayCmdPara(PROJECT, RELAY, "despertar", "--reap", repoReap);
        run(cmd, ...args); // the registered app repo, never the instance folder
      } catch {}
      anotarTick(buz, t0, "hizo");
    }, 60_000);
    await api.session.hook("context", async (req) => {
      try {
        const last = req.messages?.at(-1);
        if (last?.role !== "user" || !Array.isArray(last.content)) return; // once per turn
        const session = await api.session.get({ sessionID: req.sessionID });
        if (session?.parentID) return; // a one-shot dev
        const text = pending(session?.title, req.sessionID);
        if (text) last.content.push({ type: "text", text });
      } catch {}
    });
  },
};

}
export default createInbox(process.cwd());
