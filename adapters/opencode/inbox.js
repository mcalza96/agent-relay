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
// It also marks idle PMs: it watches inbox/ and, on any change to a mailbox with unread mail,
// writes `.correo-<PM>` (FONDO-UNICO f3). No Python per write: the single fondo process
// (`scripts/barrido.py`) attends the mark on its next cheap turn. With no registered session or
// no unread mail it writes nothing and launches nothing (`debeDespertar`, same rule as Python).
// The watcher lives here because the service outlives every turn; a waker started from a PM's
// shell command left no trace in a real run.
//
// Lanzador: el PM deja `relay inbox lanzar --pm PM-x --ticket CAL-n --prompt <ruta>`
// que escribe en `inbox/.lanzar/`. El plugin observa esa carpeta y arranca la sesión del dev con
// `opencode run`. Vive en el servicio (igual que wake.py) porque un hijo del shell del PM no
// sobrevive al turno. Tope: 10 devs en la máquina, sin tope por PM (documentado en lanzar.py).
import { createHash } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import { appendFileSync, closeSync, existsSync, fstatSync, linkSync, openSync, readFileSync, readSync, realpathSync, renameSync, rmSync, watch, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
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

export function nombrePlano(nombre) {
  return String(nombre ?? "").normalize("NFD").replace(/[\u0300-\u036f]/g, "");
}

// FONDO-SUB10: lectura acotada del log para decidir SIN lanzar Python. 128 KiB
// cubren ~1300 wakes; si un anuncio cae antes del corte se decide "hay trabajo"
// y el nucleo Python lo descarta con el log completo (fail-safe).
const IDS_ANUNCIADOS_BYTES = 128 * 1024; // = despertar.ID_ANUNCIADOS_BYTES
const FILA_UNREAD = /^\|\s*(M-\d+)\s*\|.*\|\s*unread\s*\|\s*$/;

function idsAnunciados(buzonDir, buzon, sid) {
  const ids = new Set();
  let fd;
  try { fd = openSync(join(buzonDir, ".wakes.log"), "r"); } catch { return ids; }
  try {
    const tam = fstatSync(fd).size;
    const buf = Buffer.alloc(Math.min(tam, IDS_ANUNCIADOS_BYTES));
    const leidos = readSync(fd, buf, 0, buf.length, Math.max(0, tam - buf.length));
    for (const cruda of buf.subarray(0, leidos).toString("utf8").split("\n")) {
      const p = cruda.trim().split(/\s+/);
      if (p.length >= 8 && p[3] === buzon && p[4] === "woke" && p[5] === sid && p[6] === "for")
        for (const id of p.slice(7)) ids.add(id);
    }
  } catch {}
  finally { try { closeSync(fd); } catch {} }
  return ids;
}

// DESPERTAR-SIN-SESION + FONDO-SUB10: pre-chequeo barato antes de marcar/
// lanzar. Misma regla que `despertar.debe_despertar` en Python: el buzon tiene
// sesion registrada en `.pm-sessions.json`, tiene no-leidos en su `.md` y al
// menos uno NO fue anunciado ya a esa sesion en `.wakes.log`. `test_fondo_sub10`
// fija que ambas coinciden sobre la misma tabla de casos.
export function debeDespertar(buzonDir, nombre) {
  const plano = nombrePlano(nombre);
  let registros;
  try {
    registros = JSON.parse(readFileSync(join(buzonDir, ".pm-sessions.json"), "utf8"));
  } catch { return false; }
  const entrada = registros?.[plano];
  const sid = typeof entrada === "string" ? entrada : entrada?.id;
  if (!sid) return false; // sin sesion registrada: Python diria hook+check
  let texto;
  try {
    texto = readFileSync(join(buzonDir, `${plano}.md`), "utf8");
  } catch { return false; }
  // Solo filas cuya última celda es `unread`: las ya leídas no son trabajo.
  const ids = texto.split("\n").map((l) => FILA_UNREAD.exec(l)?.[1]).filter(Boolean);
  if (ids.length === 0) return false; // sin no-leidos nuevos
  const anunciados = idsAnunciados(buzonDir, plano, sid);
  return ids.some((id) => !anunciados.has(id)); // ya anunciados a esta sesion = nada que hacer
}

// FONDO-UNICO f3: el plugin solo marca. Una escritura de buzón ya no lanza un
// Python: deja `<buzon>/.correo-<PM>` («hay correo en <buzón>») y el proceso
// único de fondo lo atiende en su próxima vuelta barata (scripts/barrido.py).
// Sin mkdir: el buzón ya existe; `escribir` es inyectable para el candado que
// cuenta lanzamientos (0 procesos por escritura).
export function marcarCorreo(buzon, nombre, escribir = writeFileSync) {
  const plano = nombrePlano(nombre);
  const ruta = join(buzon, `.correo-${plano}`);
  escribir(ruta, JSON.stringify({ buzon: plano, ts: Date.now() }) + "\n");
  return ruta;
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
const LANZAR = join(SCRIPTS, "../adapters/opencode/lanzar.py");
const timers = new Map();
let lanzarTimer = null;

// LANZAR-LIDER: una sola instancia corre el barrido (lanzar.py + --reap cada
// 60 s); las demás no lanzan procesos. Mismo protocolo que
// scripts/barrido_lider.py (TTL_S, nombre de archivo, forma del JSON): este
// lado decide SIN lanzar procesos (lee el archivo y prueba el pid con
// pidVivo, que descarta zombies); lanzar.py y wake.py --reap lo revalidan en Python por si alguien
// los invoca a mano. Un buzón = un líder: buzones distintos barren en
// paralelo sin bloquearse entre sí.
const BARRIDO_TTL_S = 150; // 2,5 ticks: un tick lento no pierde el liderazgo
const BARRIDO_ENV = "AGENT_RELAY_BARRIDO_DIR"; // solo tests: aísla el candado
const LIDER_ENV = "AGENT_RELAY_LIDER_PID";

function tieneAgentesOpenCode(buzon) {
  try {
    const registros = JSON.parse(readFileSync(join(buzon, ".pm-sessions.json"), "utf8"));
    return registros && typeof registros === "object" && Object.values(registros).some((r) =>
      r && typeof r === "object" && (r.harness ?? "opencode") === "opencode");
  } catch { return false; }
}

function barridoRuta(buzon) {
  let real;
  try { real = realpathSync(buzon); } catch { return null; }
  // Opción c: latido directo en el temporal del sistema, sin subdirectorio y
  // sin crear nada (crear directorios tripea test_buzon_huerfano). AGENT_RELAY_BARRIDO_DIR
  // apunta a un directorio que crea el test; en producción es tmpdir(), que existe.
  const sello = createHash("sha1").update(real).digest("hex").slice(0, 16);
  return join(process.env[BARRIDO_ENV] || tmpdir(), `agent-relay-barrido-lider-${sello}.json`);
}

function esLider(buzon) {
  if (!tieneAgentesOpenCode(buzon)) return false;
  const ruta = barridoRuta(buzon);
  if (!ruta) return false;
  const yo = process.pid;
  const ahora = Date.now() / 1000;
  const latido = () => JSON.stringify({ pid: yo, proyecto: buzon, ts: ahora });
  const reclamar = () => {
    // tmp + link atómico: uno gana la carrera; quien lee ve el latido entero o nada
    const tmp = `${ruta}.${yo}.${Date.now()}.tmp`;
    try {
      writeFileSync(tmp, latido());
      try { linkSync(tmp, ruta); return true; }
      catch { return false; } // otro ganó la carrera: no se lanzan procesos
    } catch { return false; }
    finally { try { rmSync(tmp, { force: true }); } catch {} }
  };
  let actual = null;
  try { actual = JSON.parse(readFileSync(ruta, "utf8")); } catch {} // sin latido o corrupto
  const vigente = (a) => a && typeof a.pid === "number" && typeof a.ts === "number"
    && a.pid !== yo && ahora - a.ts < BARRIDO_TTL_S && pidVivo(a.pid);
  if (actual && typeof actual.pid === "number" && typeof actual.ts === "number") {
    if (actual.pid === yo) {
      const tmp = `${ruta}.${yo}.tmp`;
      try { writeFileSync(tmp, latido()); renameSync(tmp, ruta); } catch {}
      return true;
    }
    if (vigente(actual)) return false; // hay líder vivo: no se lanzan procesos
  }
  // Sin líder vigente: reclamo directo por link (nunca se borra antes de
  // reclamar: eso duplicaba líderes). Si otro reclamó entre medio, se
  // revalida; solo el relevo de un resto toma el archivo con rename atómico.
  if (reclamar()) return true; // nadie reclamaba: el link decidió
  try { actual = JSON.parse(readFileSync(ruta, "utf8")); } catch { actual = null; }
  if (vigente(actual)) return false; // otro reclamó entre medio y está vigente
  const respaldo = `${ruta}.relevo-${yo}-${Date.now()}`;
  try { renameSync(ruta, respaldo); } // toma atómica del resto: solo uno gana
  catch { return false; } // otro relevó antes
  const gane = reclamar();
  try { rmSync(respaldo, { force: true }); } catch {}
  return gane;
}

function wake(file) {
  const m = /^([A-Za-z0-9][A-Za-z0-9._-]*)\.md$/.exec(file ?? "");
  if (!m) return;
  clearTimeout(timers.get(m[1])); // one write fires several events
  timers.set(m[1], setTimeout(() => {
    timers.delete(m[1]);
    try {
      // La pasada que se va a omitir no arranca Python: la misma regla que
      // `despertar.debe_despertar`, leida aqui antes de lanzar el proceso.
      // FONDO-UNICO f3: el plugin ya no lanza Python por escritura de buzón;
      // escribe una marca y el fondo la atiende en su proxima vuelta barata.
      if (!debeDespertar(root(), m[1])) return;
      marcarCorreo(root(), m[1]);
    } catch {}
  }, 2000));
}

function run(cmd, ...args) {
  if (!existsSync(root())) return; // a stale mailbox: never recreate it
  try { spawn(cmd, args, { detached: true, stdio: "ignore",
    env: { ...process.env, [LIDER_ENV]: String(process.pid) } }).unref(); } catch {}
}

function lanzarKick() {
  if (lanzarTimer) clearTimeout(lanzarTimer);
  lanzarTimer = setTimeout(() => {
    lanzarTimer = null;
    if (!esLider(root())) return; // solo el líder lanza procesos
    run("python3", LANZAR, root(), "--repo", PROJECT);
  }, 800);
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
    // Watch the mailbox and its launch queue; every minute re-read .scrum.toml and re-arm the
    // watchers if the mailbox moved. A folder that does not exist is not watched or written.
    let armed = null, watchers = [], cola = null;
    // CARGA-BUCLE: la raíz ve `.lanzar` cuando el lanzador escribe dentro;
    // solo la cola patea, así su propia escritura no se re-patea (987/30 min).
    const armarCola = (r) => {
      const qdir = join(r, ".lanzar");
      if (cola === qdir || !existsSync(qdir)) return;
      try {
        watchers.push(watch(qdir, (_, f) => {
          if (typeof f === "string" && f.endsWith(".json")) lanzarKick();
        }));
        cola = qdir;
        lanzarKick(); // pedidos ya presentes, o el primero escrito al crear la cola
      } catch {}
    };
    const arm = () => {
      const r = root();
      if (r === armed) { armarCola(r); return; }
      for (const w of watchers) try { w.close(); } catch {}
      watchers = []; cola = null;
      armed = existsSync(r) ? r : null;
      if (!armed) return;
      try { watchers.push(watch(r, (_, file) => { wake(file); armarCola(r); })); } catch {}
      armarCola(r);
    };
    arm();
    setInterval(() => {
      arm();
      const t0 = Date.now();
      const buz = root();
      if (!existsSync(buz) || !esLider(buz)) { anotarTick(buz, t0, "omitido: no-lider"); return; } // una sola instancia corre el barrido
      run("python3", LANZAR, buz, "--repo", PROJECT);   // the retry re-evaluates freed caps
      try {
        // REAP-COSTO: PROJECT es la instancia líder, a veces un worktree de dev.
        // scrum-dev.json de ese gitdir declara el checkout principal; el reap
        // debe mirar los commits de ESE repo, no los del worktree.
        // COSTO-FONDO: la pasada que se va a omitir no arranca Python: con el
        // intervalo sin vencer no se lanza `despertar --reap` (ningún proceso).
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
