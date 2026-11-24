// Ningún agente duerme en un loop, mata procesos que no lanzó ni pisa el árbol compartido.
// Plugin opencode v2: revisa cada shell antes de correr.
// Bloquea: sleep en loop (while/until/for con sleep) o sleep N>UMBRAL,
// comandos vacíos que llenan la espera (true, :, echo literal, date: espera-vacia),
// kill/pkill/killall sobre PIDs no descendientes (pkill/killall siempre),
// git que toca archivos o índice ajenos en el checkout principal (isGitBlocked),
// `question` en sesiones dev y PM (rolPregunta: worktree dev o
// AGENT_RELAY_BUZON=PM-* — el guard nunca lee el registro de PM;
// PO y sesiones fuera de relay pasan),
// `sesion-relevada` en sesiones PM/PO no registradas que mutan estado
// (la comparación vive en `inbox.py relevada`; lectura y devs pasan),
// y subagentes con rol de PM o dev.
// Cada rechazo deja línea en inbox/.bloqueos.log (fecha, sesión, comando recortado, regla).
// Errores del plugin dejan pasar el comando y lo anotan. Umbral configurable.
import { execSync, execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, readdirSync, realpathSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";
import { enforceMensajeBuzon, enforcePmSession, enforcePublicarSoloDueno, enforceMergearSoloPo, enforceSesionRelevada, enforceSesionSoloPo, enforceSkillInstalada, logBloqueo, rolPregunta, shellSegments } from "../lib/shell_guard.js";
export { isDirectPmLaunch, isMensajeConDolarExpandido, isPublicarBlocked, isSkillInstaladaDestructiva, rolPregunta, sesionToken } from "../lib/shell_guard.js";

const SLEEP_UMBRAL = 5; // segundos, configurable por dueño

// Mencionarlo (echo, heredoc, comillas) no es correrlo.
export function isLaunchctlBlocked(cmd) {
  const run = cmd.split("<<")[0]
    .replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
  return /(^|[;&|(]\s*|\bsudo\s+)launchctl\s+(bootout|unload|disable|remove|stop)\b/m.test(run);
}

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
    const proj = project;
    const r = gestionInbox(proj);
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

// TURNO-TRABADO (a): la sesión PM-ejecutable llamó `question` sin
// AGENT_RELAY_BUZON y rolPregunta la vio ajena. El guard nunca lee el
// registro (test_no_hay_interruptor); la comparación vive en Python
// (`inbox.py relevada`: registro + env + título + lecturas).
function sesionPmReclamado(root, sessionID) {
  let salida;
  try {
    const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
    salida = execFileSync("python3", [relayPy, "inbox", "relevada", root, "--sesion", sessionID],
      { encoding: "utf8", timeout: 10000, stdio: ["ignore", "pipe", "pipe"] }).trim();
  } catch {
    return null;
  }
  const m = salida.match(/^(relevada|vigente)\s+(PM-[\w.-]+)/);
  return m ? { estado: m[1], buzon: m[2] } : null;
}

function isSleepBlocked(cmd) {
  // ignora heredoc: lo que está después de << no se ejecuta, es contenido del archivo
  const effective = cmd.split("<<")[0];
  // quita strings entre comillas para no confundir `for`/`sleep` dentro de python/js con shell
  const stripped = effective.replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
  const lower = stripped;
  // si el comando ya es en segundo plano (contiene &), el sleep no bloquea el turno: se permite el umbral
  // pero el loop con sleep sigue bloqueado (aunque en segundo plano, sigue siendo 1,7h desperdiciada)
  // Solo un & suelto: 2>&1, &>, >& y && no mandan nada a segundo plano (2026-11-12: `sleep 30;
  // cat <salida> 2>&1` pasaba como si lo fuera y el agente sondeaba bloqueado).
  const isBackground = /(^|[^&>])&(?![&>])/.test(lower);
  // loop: detecta sleep dentro de un bloque do ... done
  const bodyRe = /\bdo\b([\s\S]*?)\bdone\b/g;
  let mBody;
  while ((mBody = bodyRe.exec(lower)) !== null) {
    if (/\bsleep\b/.test(mBody[1])) return { blocked: true, regla: "sleep-loop", detalle: "sleep dentro de do/done" };
  }
  if (/\b(while|until|for)\b/.test(lower) && /\bsleep\b/.test(lower) && !/\bdone\b/.test(lower)) {
    if (/\bdo\b/.test(lower)) return { blocked: true, regla: "sleep-loop", detalle: "loop con sleep sin done" };
  }
  // umbral: sleep N > SLEEP_UMBRAL (sobre stripped, sin heredoc ni strings)
  // si es background (&), no bloquea por umbral (alternativa del ticket)
  if (isBackground) return { blocked: false };
  const re = /sleep\s+(\d+(?:\.\d+)?)/g;
  let m;
  while ((m = re.exec(lower)) !== null) {
    const n = parseFloat(m[1]);
    if (n > SLEEP_UMBRAL) return { blocked: true, regla: "sleep-umbral", detalle: `sleep ${n} > ${SLEEP_UMBRAL}` };
  }
  return { blocked: false };
}

function segmentoVacio(words) {
  if (!words.length) return true; // separador de sobra (`true;`): neutral
  const head = basename(words[0]);
  const args = words.slice(1);
  // expansiones, redirecciones y globs: ya no es un literal inerte
  if (args.some(a => /[$`]/.test(a))) return false;
  if (args.some(a => /[<>]/.test(a))) return false;
  if (args.some(a => /[*?[]/.test(a))) return false;
  if (head === "true" || head === ":") return !args.some(a => a.startsWith("-"));
  if (head === "echo") return true;
  if (head === "date") return args.every(a => a === "" || a.startsWith("+"));
  return false;
}

// ESPERA-SIN-TURNOS (2026-11-23): las sesiones principales llenaban la espera del
// comando en segundo plano con turnos vacíos (~19 por sesión: `true`, `echo ok`,
// `date`). El aviso del runtime sí llega solo en un turno nuevo (diagnóstico en
// serve: `sleep 45` en segundo plano → mensaje synthetic completed + turno nuevo
// a los ~48 s), así que el chokepoint es el guard: un comando vacío se rechaza y
// el agente termina su turno en vez de sondear. Todo lo que expande variables,
// redirige o consume otra cosa (`echo "$X"`, `echo h > f`, `date +%s >> log`,
// `make test && echo done`) sigue pasando.
function isEsperaVaciaBlocked(cmd) {
  const segs = shellSegments(cmd.split("<<")[0]).filter(s => s.length);
  if (!segs.length) return { blocked: false };
  if (!segs.every(segmentoVacio)) return { blocked: false };
  const cabezas = [...new Set(segs.map(s => basename(s[0])))].join("+");
  return { blocked: true, regla: "espera-vacia", detalle: cabezas };
}

function parseKillPids(cmd) {
  // extrae PIDs numéricos de kill, ignora kill -0
  const pids = [];
  // evita kill -0 (solo chequeo)
  if (/\bkill\s+.*-0\b/.test(cmd)) return { pids: [], isCheck: true };
  const kills = cmd.split(/\bkill\b/);
  for (let i = 1; i < kills.length; i++) {
    let seg = kills[i].split(/[;\n&|]/)[0]; // hasta separador
    if (/-\s*0\b/.test(seg)) continue;
    // quita señal inicial "-9 " si existe, para no confundirla con pid
    seg = seg.replace(/^\s*-\d+\s+/, " ");
    const nums = seg.match(/\b\d+\b/g);
    if (nums) nums.forEach(n => pids.push(n));
  }
  return { pids, isCheck: false };
}

function getPsTree() {
  try {
    const out = execSync("ps -A -o pid,ppid,command 2>/dev/null || ps -o pid,ppid,command -x 2>/dev/null || ps -o pid,ppid,command 2>/dev/null", { encoding: "utf8", timeout: 2000 });
    const map = new Map(); // pid -> {ppid, cmd}
    for (const line of out.split("\n")) {
      const m = line.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/);
      if (m) map.set(m[1], { ppid: m[2], cmd: m[3] });
    }
    return map;
  } catch {
    return new Map();
  }
}

function isProtectedCommand(cmd) {
  return /verificar-commit|tsx --test|next dev/.test(cmd);
}

function isDescendantDouble(pid, launchedSet, tree1, tree2) {
  // doble del árbol: verifica en dos snapshots que el pid existe y su cadena
  if (!tree1.has(pid) || !tree2.has(pid)) return false;
  // si el pid está en launchedSet, es descendiente (lanzado por la sesión)
  if (launchedSet && launchedSet.has(pid)) return true;
  // camina padres en tree1
  let cur = pid;
  const seen = new Set();
  while (cur && !seen.has(cur)) {
    seen.add(cur);
    const node = tree1.get(cur);
    if (!node) break;
    if (launchedSet && launchedSet.has(cur)) return true;
    // si algún ancestro es un pid lanzado, también es descendiente
    cur = node.ppid;
    if (cur === "1" || cur === "0") break;
  }
  return false;
}

// --- git que pisa trabajo ajeno en el checkout compartido ---
// En el checkout principal trabajan varios agentes a la vez sobre el mismo árbol e índice. Estos
// comandos tocan archivos o el índice de todos: 20 sesiones hicieron stash y 23 checkout/restore en
// 3 días (2026-11-01..04), y uno borró los buzones. En un worktree propio se permiten.
const GIT_RULES = [
  [/^stash\b(?!\s+(list|show)\b)/, "git-stash"],
  [/^(checkout|switch|restore)\b/, "git-checkout"],
  [/^reset\b.*--(hard|merge|keep)\b/, "git-reset-hard"],
  [/^clean\b.*(?:\s-[a-zA-Z]*f|\s--force\b)/, "git-clean"],
  [/^add\b.*(\s-A\b|\s--all\b|\s\.(\s|$)|\s-u\b|\s--update\b)/, "git-add-todo"],
  [/^commit\b.*(\s-[a-zA-Z]*a[a-zA-Z]*\b|\s--all\b|\s--amend\b)/, "git-commit-todo"],
];

function gitPaths(dir) {
  return execFileSync("git", ["-C", dir, "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"],
    { encoding: "utf8", timeout: 2000, stdio: ["ignore", "pipe", "ignore"] }).trim().split("\n");
}

// El árbol compartido es el checkout principal del repo del proyecto: un worktree propio o un repo
// de prueba en /tmp no lo son. Con `gestion`, también el checkout principal del repo de gestión
// (.scrum.toml): ahí escriben a la vez PO y PMs. 2026-11-10: tras separar costos-gestion, un
// `git add -A` del PM de cotizaciones se llevó una épica ajena (39 add -A/commit -a en 3 sesiones).
// Devuelve una función dir -> bool, con caché por directorio.
export function sharedCheckout(projectDir, gestion = false) {
  let mains; // se calcula solo cuando una regla de git calza: el resto de los comandos no paga git
  const memo = new Map();
  const mainOf = (dir) => { try { return dirname(gitPaths(dir)[1]); } catch { return null; } };
  return (dir) => {
    if (mains === undefined) {
      mains = new Set([mainOf(projectDir)]);
      if (gestion) mains.add(mainOf(raizGestion(projectDir)));
      mains.delete(null);
    }
    if (!mains.size) return false;
    if (!memo.has(dir)) {
      let top = null;
      try { top = gitPaths(dir)[0]; } catch {}
      memo.set(dir, mains.has(top));
    }
    return memo.get(dir);
  };
}

// La metadata privada permanece aunque alguien haya borrado el directorio del worktree.
// No inferimos propiedad por el nombre de la rama: las ramas ajenas siguen permitidas.
function managedWorktrees(repo) {
  let common;
  try { common = gitPaths(repo)[1]; } catch { return []; }
  const records = [];
  let dirs;
  try { dirs = readdirSync(join(common, "worktrees")); } catch { return []; }
  for (const dir of dirs) {
    try {
      const gd = join(common, "worktrees", dir);
      const data = JSON.parse(readFileSync(join(gd, "scrum-dev.json"), "utf8"));
      const linked = dirname(readFileSync(join(gd, "gitdir"), "utf8").trim());
      if (data.directory !== linked || !data.id || !data.gestion || !data.branch ||
          gitPaths(data.project)[1] !== common) continue;
      records.push(data);
    } catch {}
  }
  return records;
}

const canonicalPath = path => { try { return realpathSync(path); } catch { return resolve(path); } };
const shellQuote = value => "'" + value.replace(/'/g, "'\\''") + "'";

function managedCloseBlocked(words, target) {
  let paths = [], branches = [];
  if (words[0] === "worktree" && ["unlock", "remove"].includes(words[1])) {
    paths = words.slice(2).filter(word => !word.startsWith("-"));
  } else if (words[0] === "branch" && words.slice(1).some(word =>
      word === "--delete" || /^-[a-zA-Z]*[dD][a-zA-Z]*$/.test(word))) {
    // -r elimina referencias remotas de seguimiento; no la rama local administrada.
    if (words.slice(1).some(word => word === "--remotes" || /^-[a-zA-Z]*r[a-zA-Z]*$/.test(word))) return null;
    branches = words.slice(1).filter(word => !word.startsWith("-"));
  } else if (words[0] === "update-ref" && words.slice(1).some(word => ["-d", "--delete"].includes(word))) {
    branches = words.slice(1).filter(word => !word.startsWith("-"));
  } else return null;
  const data = managedWorktrees(target).find(data =>
    paths.some(path => canonicalPath(resolve(target, path)) === canonicalPath(data.directory) ||
      (!path.includes("/") && path === basename(data.directory))) ||
    branches.some(branch => branch === data.branch || branch === "refs/heads/" + data.branch));
  if (!data) return null;
  const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
  const citar = (...args) => relayCmdPara(data.project, relayPy, ...args).map((w, i) =>
    (i === 1 || (i > 3 && !w.startsWith("-") && !/^(<SHA-[^>]*>|[0-9a-f]{5,64})$/.test(w)))
      ? shellQuote(w) : w).join(" ");
  let sha = "<SHA-main>";
  for (const ref of ["refs/remotes/origin/main", "refs/heads/main"]) {
    try { sha = execFileSync("git", ["-C", data.project, "rev-parse", "--verify", ref],
      { encoding: "utf8", timeout: 2000, stdio: ["ignore", "pipe", "ignore"] }).trim(); break; } catch {}
  }
  const inbox = join(data.gestion, "inbox");
  const cerrar = citar("dev_worktree", "cerrar", inbox, ...(data.linea ? ["--linea", data.linea] : ["--pedido", data.id]), "--integrado", sha, "--sincronizar");
  // Una entrega reemplazada nunca entra a main: no se cierra, se descarta.
  let integrada = true;
  try {
    execFileSync("git", ["-C", data.project, "merge-base", "--is-ancestor", data.branch, sha],
      { timeout: 2000, stdio: ["ignore", "pipe", "ignore"] });
  } catch { integrada = false; }
  const alternativa = integrada ? null :
    citar("dev_worktree", "descartar", inbox, "--pedido", data.id, "--motivo", "<texto>");
  return { blocked: true, regla: "git-cierre-administrado", detalle: data.id,
    command: cerrar, alternativa };
}

// Dueño 2026-11-16 (P2): a main de la aplicación se entra solo por `relay dev_worktree mergear`
// (pedido, línea o retoque del PO con tope y gate). Del 10 al 12/11 hubo 28 commits directos en main
// y del 13 al 16/11 el PO mergeó 13 PR propios con gh pr merge, sin gate.
const pushesMain = (args) => args.filter(word => !word.startsWith("-")).slice(1)
  .some(spec => ["main", "refs/heads/main"].includes(spec.replace(/^\+/, "").split(":").pop()));

// Devuelve { blocked, regla, detalle }. cwd es el directorio de la sesión; `cd X` y `git -C X`
// mueven el destino. isShared dice si un directorio es el árbol compartido (sharedCheckout);
// isApp, si es un árbol (principal o worktree) del repositorio de la aplicación.
export function isGitBlocked(cmd, cwd, isShared, isApp = () => false) {
  let dir = cwd;
  for (const words of shellSegments(cmd.split("<<")[0])) {
    if (words[0] === "cd" && words[1]) {
      const target = words[1].replace(/^~(?=\/|$)/, process.env.HOME || "~");
      dir = target.startsWith("/") ? target : join(dir, target);
      continue;
    }
    while (/^\w+=/.test(words[0] || "")) words.shift();
    if (words[0] === "gh" && words[1] === "pr" && words[2] === "merge")
      return { blocked: true, regla: "integrar-a-main", detalle: "gh pr merge" };
    if (words.shift() !== "git") continue;
    let target = dir;
    while (words[0]?.startsWith("-")) {
      const option = words.shift();
      if (option === "-C" || option === "-c") {
        const value = words.shift();
        if (value === undefined) break;
        if (option === "-C") target = value.startsWith("/") ? value : join(target, value);
      } else if (!["--no-pager", "--paginate", "--no-optional-locks"].includes(option)) break;
    }
    if (words[0] === "push" && pushesMain(words.slice(1)) && isApp(target))
      return { blocked: true, regla: "integrar-a-main", detalle: `git ${words.join(" ").slice(0, 40)}` };
    const managed = managedCloseBlocked(words, target);
    if (managed) return managed;
    if (words[0] === "commit") {
      for (let i = 1; i < words.length; i++) {
        if (["-m", "--message"].includes(words[i]) && i + 1 < words.length) words[++i] = "";
      }
    }
    const command = words.map(word => /\s/.test(word) ? '""' : word).join(" ");
    const rule = GIT_RULES.find(([re]) => re.test(command));
    if (rule && (rule[1] === "git-stash" || isShared(target))) return { blocked: true, regla: rule[1], detalle: `git ${command.slice(0, 40)}` };
  }
  return { blocked: false };
}

// memoria de PIDs lanzados por sesión (via tool.execute.after)
const launchedBySession = new Map(); // sessionID -> Set(pid)

// 2026-11-10: un PO de costos creó 78 subagentes «PM-*» y 37 «Dev COT-*»: sin buzón ni worktree, y
// 100 de 152 «dev» subagentes commitearon en el checkout principal. Un PM es una sesión principal con
// buzón y un dev sale de `inbox.py lanzar`; el subagente queda para análisis auxiliar.
const ROL_SUBAGENTE = /^\s*(pm|dev)\b/i;
// ESPERA-SIN-TURNOS (2026-11-23): medido en 3 sesiones archivadas, un comando
// largo mandado a segundo plano justo antes del primer turno vacío (registrar-pr
// 220, integrar, suite/unittest) deja al agente sondeando (`true`, `echo ok`,
// `echo "esperando"`, `date`) hasta leer la salida 1-10 turnos después; el
// `opencode run` de prueba espera al job (`waiting for 1 background job`) y lo
// entrega, así que el sondeo igual gasta turnos. Un dev one-shot no tiene
// trabajo paralelo: su comando largo corre en primer plano con tope suficiente
// para el gate (>= gate_tope_s + margen), en vez de ir a segundo plano. PO/PM
// conservan el segundo plano: sí tienen trabajo paralelo. El rol se reusa del
// que ya distingue `question` (worktree dev o AGENT_RELAY_BUZON=PM-*): sin
// segundo criterio. No se registra en .bloqueos.log: no se bloqueó nada.
export const GATE_TOPE_DEFECTO_S = 900; // par de umbrales.py POR_DEFECTO
export const MARGEN_ESPERA_S = 120; // margen sobre el tope del gate
export function topeEsperaDevMs(projectDir) {
  let tope = GATE_TOPE_DEFECTO_S;
  try {
    const datos = JSON.parse(readFileSync(join(raizGestion(projectDir), "umbrales.json"), "utf8"));
    if (Number.isFinite(+datos.gate_tope_s) && +datos.gate_tope_s > 0) tope = +datos.gate_tope_s;
  } catch {}
  return (tope + MARGEN_ESPERA_S) * 1000;
}
// --- comandos largos en segundo plano ---
// Medido 2026-11-09..11: los devs pasaban el 47 % del tiempo activo esperando la shell, y 3,8 de
// esas 4,2 h eran 76 comandos de más de 30 s (gate, tests, tsc). En segundo plano el agente sigue
// trabajando y opencode lo despierta con la salida al terminar.
// SEGUNDO-PLANO-FP (2026-11-20): registrar-pr corre el gate (mediana 156 s, MECANISMOS
// fila 3) y mergear la cola+gate (mediana 162 s, fila 22): rojos en toda copia, igual
// que cerrar/integrar/reubicar/descartar. Lo rápido (entregar, preview, linea, inbox,
// focus, wake, status) queda verde por esAyudante.
const LENTO = /verificar-commit|scripts\/suite\.sh|dev_worktree\.py\s+(cerrar|integrar|reubicar|descartar|registrar-pr|mergear)\b|relay(\.py|\.pyz)?\s+dev_worktree\s+(cerrar|integrar|reubicar|descartar|registrar-pr|mergear)\b/;
const LARGO = [
  LENTO,
  // La herramienta es el comando del segmento (directo, por npx/pnpm exec o node_modules/.bin).
  // tsx siempre corre un script (compila+ejecuta, p. ej. un puppeteer de minutos): va a segundo
  // plano con o sin --test (2026-11-12); node sigue exigiendo --test para no mandar `node -v`.
  // 2026-11-12: el runner admite ruta absoluta antes (`.../bin/npx tsc`, nvm) y `npx --prefix DIR`.
  /^((\S*\/)?(npx|bunx)\s+|(pnpm|yarn)\s+(exec\s+|dlx\s+)?)?(\S*\/)?(vitest|jest|pytest|tsc|eslint|next\s+(build|typegen|dev))\b/,
  /^npx\s+--prefix\s+\S+\s+(\S*\/)?(vitest|jest|pytest|tsc|eslint|next\s+(build|typegen|dev))\b/,
  /^(npm|pnpm|yarn)\s+(run\s+)?(test|build|lint|typecheck|dev)\b|^(npx\s+)?(\S*\/)?tsx\b|^(npx\s+)?(\S*\/)?node\s+--test\b|^python3?\s+-m\s+(unittest|pytest)\b/,
  /^gh\s+(pr\s+checks|run\s+watch)\b|^git\s+(-[Cc]\s+\S+\s+|-\S+\s+)*push\b/,
  // Recorrer una raíz del sistema tarda (44 s el home, /var/folders, /opt/homebrew); un directorio
  // del proyecto, no. Raíz = ~, $HOME o ruta absoluta de hasta dos niveles.
  /^find\s+(~|\$HOME|(\/[^/\s]+){0,2})\/?(\s|$)/,
  // 2026-11-12: fugas medidas desde el gate (4,7 h, 36 comandos >=30 s sin background, ~45 min
  // de turno bloqueado). `scripts/*.sh` (salud, limpiar-builds), curl a localhost colgado,
  // `node -e` con sondeo (setTimeout), chrome headless screenshot y python script/heredoc/-c.
  /^bash\s+\S*scripts\/\S*\.sh\b/,
  /^curl\b.*(localhost|127\.0\.0\.1)/,
  /^node\s+-e\b[\s\S]*setTimeout/,
  /--headless[\s\S]*--screenshot|--screenshot[\s\S]*--headless/,
  /^python3?\s+(<<|-c\b|\S+\.py\b)/,
  // 2026-11-13: `opencode run --session` le habla a otra sesión y espera su respuesta (100 s
  // en 7 llamadas desde el gate; las `--format json` son instantáneas y quedan fuera).
  /^(\S*\/)?opencode\s+run\b[\s\S]*--session\b/,
];
const SOLO_LEE = /^(grep|rg|echo|printf|cat|sed|awk|head|tail|less|wc|ls)$/;
// Cada comando que corre de verdad, con el directorio del último `cd` antes de él. Mencionarlo (grep,
// echo, heredoc) no es correrlo. X=1, /usr/bin/time -p, env -i Y=2, nohup: el prefijo no es el
// comando, solo al inicio (el argumento de bash -c 'X=1 npx tsx --test' también empieza con X=).
function commandsOf(cmd, dir = null) {
  const out = [];
  // "<<..." es heredoc: el contenido no se ejecuta, pero el `<<` sí dice que el comando alimenta
  // un script (p. ej. `python3 << 'PY'`). Se marca para que el gate lo vea; el contenido sigue
  // cortado (2026-11-12). Mencionarlo (`echo 'a << b'`) no lo marca como largo: echo es SOLO_LEE.
  const head = cmd.split("<<")[0];
  const marked = head + (head.length < cmd.length ? " <<HEREDOC" : "");
  for (const words of shellSegments(marked)) {
    const args = [...words];
    const prefijo = w => /^\w+=/.test(w) || /^(time|nohup|env|command|exec)$/.test(w.split("/").pop());
    while (args.length && prefijo(args[0])) {
      args.shift();
      while (/^-/.test(args[0] || "")) args.shift();
    }
    if (args[0] === "cd") dir = args[1] || dir;
    else if (/^(ba|z)?sh$/.test(args[0] || "") && args[1] === "-c") out.push(...commandsOf(args[2] || "", dir));
    else if (args.length) out.push({ segment: args.join(" "), dir });
  }
  return out;
}

// 2026-11-18: los ayudantes de la skill (relay inbox read/send/ack, relay dev_worktree
// entregar, o el .py directo bajo scripts/) tardan 0,2-1,5 s en primer plano; en segundo
// plano el resultado volvía a 0,8 s de mediana y 4,8 s p90, con lectura del archivo o
// despertar sintético (2.418 llamadas del 13 al 17-11). Los lentos de la
// skill siguen en LENTO. Solo cuenta la ruta absoluta (o ~/) a esta misma copia de la
// skill, o `relay` con un módulo que existe en sus scripts (sin tabla a mano).
// SEGUNDO-PLANO-FP (2026-11-20): la misma ayuda vive en varias copias (skill instalada,
// checkout principal, worktrees) y se invoca con ruta relativa desde el worktree: 244
// bloqueos sobre copias byte-idénticas + 46 relativos. La identidad es el contenido,
// no la ruta: si el archivo es byte-idéntico al de SKILL, vale en cualquier copia.
// Lo lento se decide en LENTO por (script, subcomando), igual en toda copia.
const SKILL = canonicalPath(fileURLToPath(new URL("../../", import.meta.url)));
function referenciaAyudante(base) {
  for (const d of ["scripts", "adapters/opencode"]) {
    try {
      const p = join(SKILL, d, base);
      if (existsSync(p)) return p;
    } catch {}
  }
  return null;
}
function esAyudante(segment, base = null) {
  const [prog, first = "", second = ""] = segment.split(" ");
  let modulo = null;
  if (prog.split("/").pop() === "relay" && first && !first.startsWith("-")) modulo = first;
  else if (/^python3?$/.test(prog.split("/").pop()) && first.split("/").pop() === "relay.py" &&
    second && !second.startsWith("-")) modulo = second;
  if (modulo) {
    try { return existsSync(join(SKILL, "scripts", modulo + ".py")); } catch { return false; }
  }
  const [python, script = ""] = [prog, first];
  if (!/^python3?$/.test(python.split("/").pop()) || !script.endsWith(".py")) return false;
  let ruta = script.replace(/^(~|\$HOME)(?=\/)/, process.env.HOME || "~");
  if (!ruta.startsWith("/")) {
    if (!base) return false;
    ruta = join(base, ruta);
  }
  const dir = canonicalPath(dirname(ruta));
  if ([join(SKILL, "scripts"), join(SKILL, "adapters", "opencode")].includes(dir)) return true;
  const ref = referenciaAyudante(ruta.split("/").pop());
  if (!ref) return false;
  try {
    return readFileSync(ruta, "utf8") === readFileSync(ref, "utf8");
  } catch {
    return false; // no existe o no se lee: copia desconocida, bloquea
  }
}

export function isLongCommand(cmd, base = null) {
  return commandsOf(cmd, base).some(({ segment, dir }) => {
    const abs = !dir ? base : dir.startsWith("/") ? dir : base ? join(base, dir) : null;
    return !SOLO_LEE.test(segment.split(" ")[0].split("/").pop()) &&
      !/(^|\s)--(help|version)\b/.test(segment) &&
      (LENTO.test(segment) || !esAyudante(segment, abs) && LARGO.some(re => re.test(segment)));
  });
}

// Un servidor por worktree (dueño, 2026-11-12): un dev dejó 4 next dev vivos en el mismo worktree
// en 6 minutos, cada uno en otro puerto. next dev recarga solo; el que ya está sirve.
const SERVIDOR = /^(npx\s+|bunx\s+|(pnpm|yarn)\s+(exec\s+)?)?(\S*\/)?next\s+(dev|start)\b|^(npm|pnpm|yarn|bun)\s+(run\s+)?(dev|start)\b/;
export function serverDir(cmd, base) {
  const hit = commandsOf(cmd).find(({ segment }) => SERVIDOR.test(segment) && !/(^|\s)--(help|version)\b/.test(segment));
  if (!hit) return null;
  return resolve(base, (hit.dir || ".").replace(/^~(?=\/|$)/, process.env.HOME || "~"));
}

// Tope de la máquina (dueño, 2026-11-12): 18 next dev en 35 min, cada uno en otro worktree o en
// /tmp/prevNNN, saturaron el equipo hasta reiniciarlo. El duplicado por directorio no los veía.
export const TOPE_SERVIDORES = 5;

// Servidores next escuchando en la máquina: { pid, port, cwd }.
export function nextServers() {
  const real = p => { try { return realpathSync(p); } catch { return p; } };
  const run = args => spawnSync(args[0], args.slice(1), { encoding: "utf8", timeout: 3000 }).stdout || "";
  const ports = new Map();
  let pid = null;
  for (const l of run(["lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]).split("\n")) {
    if (l[0] === "p") pid = l.slice(1);
    else if (l[0] === "n" && pid && !ports.has(pid)) ports.set(pid, l.slice(1).split(":").pop());
  }
  if (!ports.size) return [];
  const next = new Set(run(["ps", "-o", "pid=,command=", "-p", [...ports.keys()].join(",")]).split("\n")
    .map(l => l.trim().match(/^(\d+)\s+(.*)$/)).filter(m => m && /next/.test(m[2])).map(m => m[1]));
  if (!next.size) return [];
  const found = [];
  for (const l of run(["lsof", "-a", "-d", "cwd", "-Fpn", "-p", [...next].join(",")]).split("\n")) {
    if (l[0] === "p") pid = l.slice(1);
    else if (l[0] === "n" && pid) found.push({ pid, port: ports.get(pid), cwd: real(l.slice(1)) });
  }
  return found;
}

export function serversIn(dir, all = nextServers()) {
  const root = (() => { try { return realpathSync(dir); } catch { return dir; } })();
  return all.filter(s => s.cwd === root || s.cwd.startsWith(root + "/"));
}

export function isSubagentRolBlocked(tool, input) {
  if (tool !== "subagent" && tool !== "task") return false;
  return ROL_SUBAGENTE.test((input && input.description) || "");
}

export function createGuard(project) {
return {
  id: "scrum-kanban-agents.guard",
  setup: async (ctx) => {
    const inboxRoot = inboxRootFrom(ctx, project);
    const projectDir = (ctx.location && ctx.location.directory) || project;
    const isShared = sharedCheckout(projectDir);
    // Escribir en la gestión es legítimo para los devs (reportes); solo el git que pisa todo se bloquea allí.
    const isSharedGit = sharedCheckout(projectDir, true);
    const repoDe = (dir) => { try { return gitPaths(dir)[1]; } catch { return null; } };
    const isApp = (dir) => { const repo = repoDe(dir); return repo !== null && repo === repoDe(projectDir); };
    // DIST-MODO: el ejecutable del proyecto (binario o código) para los
    // comandos que el guard sugiere. <skill> era el checkout: en modo
    // binario apunta al relay.pyz del proyecto.
    const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
    // DIST-MODO-R2 (revisión M-1167): relayCmdPara lanza con relay
    // desconocido o sin pyz; sin envolver, el setup rechaza y el guard no
    // carga en silencio. Envuelto: el guard carga igual y el aviso trae el
    // error de config donde iría el comando.
    let DETENER;
    try {
      DETENER = relayCmdPara(project, relayPy, "dev_worktree", "detener-preview",
        "<inbox>", "--pid", "<PID>", "--puerto", "<PUERTO>",
        "--por", "<tu buzón>", "--motivo", "<por qué lo bajas>").join(" ");
    } catch (e) {
      DETENER = `(relay roto: ${e && e.message ? e.message : e}; revisa relay en .scrum.toml)`;
    }

    // hook antes de ejecutar herramienta
    await ctx.tool.hook("execute.before", async (event) => {
      try {
        if (["write", "edit"].includes(event.tool)) {
          const path = event.input?.path || event.input?.filePath;
          let parent = path ? dirname(resolve(projectDir, path)) : null;
          while (parent && !existsSync(parent) && parent !== dirname(parent)) parent = dirname(parent);
          if (path && !isShared(projectDir) && isShared(parent)) {
            logBloqueo(inboxRoot, event.sessionID || "unknown", path, "escritura-principal");
            throw new Error("bloqueado: escritura-principal. Este dev trabaja en su worktree; usa la ruta de su encargo.");
          }
          // SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no escribe en la gestión.
          enforceSesionRelevada(inboxRoot, event, projectDir);
          return;
        }
        if (isSubagentRolBlocked(event.tool, event.input)) {
          logBloqueo(inboxRoot, event.sessionID || "unknown", event.input.description, "subagente-rol");
          throw new Error("bloqueado: subagente-rol. Un PM es una sesión principal con buzón: " +
            "`inbox.py send <inbox> --to PM-x --from <tú> \"<encargo>\"`. Un dev se lanza con " +
            "`inbox.py lanzar <inbox> --pm PM-x --ticket <id> --prompt <ruta> --repo <app>`. " +
            "Los subagentes son solo para análisis auxiliar.");
        }
        // SIN-QUESTION (2026-11-20): ningún dev ni PM pregunta al humano con `question`.
        // TURNO-TRABADO (a): sin AGENT_RELAY_BUZON rolPregunta no ve a la sesión
        // PM; el relevo por Python la recupera por registro/título/lecturas.
        if (event.tool === "question") {
          let rol = rolPregunta(event.sessionID || "unknown", projectDir, inboxRoot);
          if (rol.rol !== "dev" && rol.rol !== "pm") {
            const pm = sesionPmReclamado(inboxRoot, event.sessionID || "unknown");
            if (pm) rol = { rol: "pm", detalle: `${pm.estado}:${pm.buzon}` };
          }
          if (rol.rol === "dev" || rol.rol === "pm") {
            logBloqueo(inboxRoot, event.sessionID || "unknown", "question", "question", rol.detalle);
            const destino = rol.rol === "dev" ? "--to <tu PM> --from dev-<tu ticket>" : "--to PO --from <tu buzón>";
            const [rcmd, ...rargs] = relayCmdPara(project, relayPy,
              "inbox", "send", inboxRoot, ...destino.split(" "), '"[bloqueo] <tu pregunta>"');
            throw new Error(`bloqueado: question (${rol.rol}, ${rol.detalle}). Ningún dev ni PM ` +
              `pregunta al humano: pregunta por buzón con \`${[rcmd, ...rargs].join(" ")}\` y termina ` +
              `el turno; te responden por buzón y el wake te despierta. Si solo esperabas un comando ` +
              `largo, no preguntes: ya corre en segundo plano (background: true) y opencode te avisa ` +
              `con la salida al terminar, no la sondees.`);
          }
          return;
        }
        if (event.tool !== "shell" && event.tool !== "bash") return;
        const cmd = (event.input && event.input.command) || "";
        if (!cmd) return;
        const sessionID = event.sessionID || "unknown";
        enforcePmSession(inboxRoot, event);
        enforceSkillInstalada(inboxRoot, event);
        enforceSesionSoloPo(inboxRoot, event, projectDir);
        enforceMensajeBuzon(inboxRoot, event);
        // SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no muta estado.
        enforceSesionRelevada(inboxRoot, event, projectDir);
        enforcePublicarSoloDueno(inboxRoot, event, projectDir);
        enforceMergearSoloPo(inboxRoot, event, projectDir);
        const dirServidor = serverDir(cmd, (event.input && event.input.workdir) || projectDir);
        const todos = dirServidor ? nextServers() : [];
        const vivos = dirServidor ? serversIn(dirServidor, todos) : [];
        if (vivos.length) {
          const lista = vivos.map(v => `puerto ${v.port} (pid ${v.pid})`).join(", ");
          logBloqueo(inboxRoot, sessionID, cmd, "servidor-duplicado", lista);
          throw new Error(`bloqueado: servidor-duplicado. Ya hay un servidor en ${dirServidor}: ${lista}. ` +
            "Úsalo: next dev recarga solo con tus cambios. Un worktree tiene un solo localhost; el PM muestra " +
            "lo integrado en el de su línea.");
        }
        if (todos.length >= TOPE_SERVIDORES) {
          const lista = todos.map(v => `puerto ${v.port} pid ${v.pid} en ${v.cwd}`).join("; ");
          logBloqueo(inboxRoot, sessionID, cmd, "tope-servidores", lista);
          throw new Error(`bloqueado: tope-servidores. Ya hay ${todos.length} servidores next en la máquina ` +
            `(tope ${TOPE_SERVIDORES}): ${lista}. Reutiliza uno de tu worktree o baja uno que ya no se use con ` +
            `${DETENER}. Queda registrado quién lo bajó y por qué.`);
        }
        // Si otra regla lo bloquea, el throw de abajo gana; si no, corre sin bloquear al agente.
        // SEGUNDO-PLANO-FP: con el workdir los ayudantes relativos resuelven a su copia.
        // ESPERA-SIN-TURNOS: en sesión dev el largo corre en primer plano con tope
        // para el gate (topeEsperaDevMs); PO/PM conservan el segundo plano.
        if (!event.input.background && isLongCommand(cmd, event.input.workdir || projectDir)) {
          if (rolPregunta(event.sessionID || "unknown", projectDir, inboxRoot).rol === "dev") {
            event.input = { ...event.input, timeout: topeEsperaDevMs(projectDir) };
          } else {
            event.input = { ...event.input, background: true };
            logBloqueo(inboxRoot, sessionID, cmd, "segundo-plano");
          }
        }

        // --- sleep ---
        const sleepRes = isSleepBlocked(cmd);
        if (sleepRes.blocked) {
          logBloqueo(inboxRoot, sessionID, cmd, sleepRes.regla, sleepRes.detalle);
          throw new Error(
            `bloqueado: ${sleepRes.regla} (${sleepRes.detalle}). ` +
            `No se permite sleep en loop (while/until/for con sleep) ni sleep N con N>${SLEEP_UMBRAL} (umbral ${SLEEP_UMBRAL}s configurable). ` +
            `Alternativa: corre el comando en segundo plano (background: true) y sigue con otra cosa o termina el turno: opencode te despierta con la salida al terminar, no la sondees; ` +
            `o usa \`bash scripts/suite.sh --resultado\` si ya existe. Motivo: sleep en loop bloquea el turno y desperdicia 1,7 h-agente.`
          );
        }

        // --- espera vacía ---
        const esperaRes = isEsperaVaciaBlocked(cmd);
        if (esperaRes.blocked) {
          // literal, no esperaRes.regla: el candado SYNC-REGLAS
          // (test_sync_reglas.py) solo permite sleepRes/gitRes dinámicas.
          logBloqueo(inboxRoot, sessionID, cmd, "espera-vacia", esperaRes.detalle);
          throw new Error(
            `bloqueado: ${esperaRes.regla} (${esperaRes.detalle}). ` +
            `No llenes la espera con turnos vacíos: termina tu turno: opencode te entrega ` +
            `la salida del comando en segundo plano cuando termine. El aviso llega solo ` +
            `en un turno nuevo, no lo sondees.`
          );
        }

        // --- git en el checkout compartido ---
        const gitRes = isGitBlocked(cmd, projectDir, isSharedGit, isApp);
        if (gitRes.blocked) {
          logBloqueo(inboxRoot, sessionID, cmd, gitRes.regla, gitRes.detalle);
          if (gitRes.regla === "integrar-a-main") {
            const [rcmd, ...rargs] = relayCmdPara(project, relayPy, "dev_worktree", "mergear", inboxRoot, "--pr", "<N>");
            throw new Error(`bloqueado: ${gitRes.regla} (${gitRes.detalle}). A main de la aplicación se entra solo con ` +
              `\`${[rcmd, ...rargs].join(" ")}\`: ` +
              `un pedido o una línea con su PR registrado, o un retoque tuyo (PR contra main de hasta +150 líneas, ` +
              `gate sobre el head). Más grande, encárgalo a un PM.`);
          }
          if (gitRes.regla === "git-cierre-administrado") {
            throw new Error(`bloqueado: ${gitRes.regla} (${gitRes.detalle}). El PO debe cerrar con preview apagado e integración verificada. Ejecuta: ${gitRes.command}.${gitRes.alternativa ? ` Si la entrega no se va a integrar, descártala con: ${gitRes.alternativa}.` : ""} Si falla, conserva el worktree y reporta el error; no uses force ni borres la rama a mano.`);
          }
          throw new Error(
            `bloqueado: ${gitRes.regla} (${gitRes.detalle}) en el checkout compartido. Otros agentes tienen ` +
            `cambios sin commitear en este mismo árbol e índice; stash, checkout, restore, reset --hard, clean, ` +
            `add -A y commit -a/--amend los pisan. Qué hacer: commitea solo lo tuyo con ` +
            `\`git add <archivo nuevo>\` y \`git commit --only <tus archivos> -m ...\`; deja los cambios ajenos ` +
            `como están; para leer otra versión usa \`git show <sha>:<ruta>\`. Si necesitas un árbol limpio, ` +
            `trabaja en tu worktree. Los stashes son globales al repositorio y siguen bloqueados allí.`
          );
        }

        // --- el barrido no se apaga ---
        // 2026-11-05: el plan de pausa de ORDEN-5 hizo bootout del barrido; el dueño de la
        // pausa se detuvo y nadie lo notó en una hora. Pausar es escribir inbox/.pausa, no apagar launchd.
        if (isLaunchctlBlocked(cmd)) {
          logBloqueo(inboxRoot, sessionID, cmd, "launchctl-barrido");
          throw new Error(
            `bloqueado: launchctl bootout/unload/disable/remove/stop. El barrido vigila que ` +
            `el trabajo avance, y más que nunca durante una pausa. ` +
            `Qué hacer: para pausar, escribe \`<PM dueño> <ticket>\` en la primera línea de inbox/.pausa; ` +
            `el barrido deja de empujar a los demás y de lanzar devs, y sigue vigilando al dueño. ` +
            `Si de verdad hay que bajar un servicio, lo hace el dueño a mano.`
          );
        }

        // --- kill / pkill / killall ---
        const effectiveCmd = cmd.split("<<")[0];
        const strippedKill = effectiveCmd.replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
        const hasKill = /\b(kill|pkill|killall)\b/.test(strippedKill);
        if (!hasKill) return;

        // pkill / killall por nombre siempre bloqueados
        if (/\b(pkill|killall)\b/.test(strippedKill)) {
          logBloqueo(inboxRoot, sessionID, cmd, "pkill-bloqueado");
          throw new Error(
            `bloqueado: pkill/killall por nombre siempre bloqueado. No se puede saber de quién es el proceso. ` +
            `Motivo: proteger verificar-commit.sh, sus tsx --test y los servidores next dev ajenos. El candado huérfano se recupera solo. ` +
            `Qué hacer: espera el turno de la cola (verificar-commit se encola) o avisa al PM. Alternativa para tu propio proceso: usa kill con PID descendiente de tu sesión.`
          );
        }

        // kill -0 es solo chequeo, se permite
        if (/\bkill\b[^;]*-0\b/.test(strippedKill)) return;

        // kill con PID
        const { pids, isCheck } = parseKillPids(strippedKill);
        if (isCheck) return;
        if (pids.length === 0) {
          // kill sin PID explícito (ej: kill %1, kill $$) -> es job control propio, se permite
          if (/\bkill\s+[%$]/.test(strippedKill) || /\bkill\s+-[0-9]+\s+[%$]/.test(strippedKill)) return;
          // lsof | xargs kill sin PID visible -> bloquea por precaución (no se sabe de quién es)
          if (/lsof/i.test(strippedKill) && /xargs\s+kill/.test(strippedKill)) {
            logBloqueo(inboxRoot, sessionID, cmd, "kill-lsof-bloqueado");
            throw new Error(
              `bloqueado: kill via lsof/xargs sin PID explícito. No se puede verificar descendencia. ` +
              `Qué hacer: espera el turno de la cola o avisa al PM. Si es tu propio next dev, usa kill con PID que hayas lanzado (echo $!).`
            );
          }
          // si no hay PID numérico, deja pasar (ej: kill %1)
          return;
        }

        // para cada PID, verifica descendencia y protección
        const launchedSet = launchedBySession.get(sessionID) || new Set();
        // doble snapshot del árbol
        const tree1 = getPsTree();
        // pequeña pausa para doble verificación (sin sleep en loop: usa timeout de ps)
        let tree2 = tree1;
        try {
          execSync("ps -o pid -p 1 >/dev/null 2>&1", { timeout: 50 });
          tree2 = getPsTree();
        } catch {}

        for (const pid of pids) {
          const node = tree1.get(pid) || tree2.get(pid);
          const targetCmd = node ? node.cmd : "";
          // protegido: verificar-commit, tsx --test, next dev (nunca se tocan)
          if (isProtectedCommand(targetCmd) || isProtectedCommand(strippedKill)) {
            logBloqueo(inboxRoot, sessionID, cmd, "kill-protegido", `pid ${pid} ${targetCmd.slice(0,40)}`);
            throw new Error(
              `bloqueado: kill sobre PID protegido (verificar-commit.sh, tsx --test o next dev ajeno) pid ${pid}. ` +
              `El candado huérfano de verificar-commit se recupera solo. Qué hacer: espera el turno de la cola o avisa al PM. ` +
              `Si es un servidor next que sobra (de cualquier sesión): ${DETENER}.`
            );
          }
          const descendant = isDescendantDouble(pid, launchedSet, tree1, tree2);
          if (!descendant) {
            // si el pid no existe en el árbol, puede ser que ya terminó; deja pasar (no hay proceso que matar)
            if (!tree1.has(pid) && !tree2.has(pid)) {
              // pid ya no existe, no bloquea (es inofensivo)
              continue;
            }
            logBloqueo(inboxRoot, sessionID, cmd, "kill-ajeno", `pid ${pid}`);
            throw new Error(
              `bloqueado: kill sobre PID no descendiente de la sesión (pid ${pid}). Solo se permite kill sobre PIDs que descienden de procesos lanzados por tu misma sesión. ` +
              `Motivo: una sesión mató la verificación de otra (kill 70649 sobre verificar-commit.sh ajeno). ` +
              `Qué hacer: espera el turno de la cola o avisa al PM.`
            );
          }
        }
        // si todos los pids son descendientes, deja pasar
      } catch (e) {
        // si el error es nuestro bloque (throw), se propaga para bloquear; si es error interno, deja pasar
        if (e && e.message && e.message.startsWith("bloqueado:")) throw e;
        // error interno del plugin: deja pasar y anota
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
        // primera versión registraba el `PID: N` del texto de salida, pero
        // ese texto puede venir del proceso: result.output.output es el
        // stdout del comando y result.content lo mezcla con el aviso del
        // runtime, así que un proceso puede imprimir `PID: <víctima>` y
        // lograr que se registre como propio. La autorización usa solo
        // metadatos del lanzador (opencode-real v2.3.0): event.sessionID
        // (la sesión que lanzó la llamada, la pone el runtime),
        // event.input.background (el fondo lo pidió el agente o el guard,
        // ambos del lado lanzador) y event.result.metadata.pid (el PID que
        // el runtime observó al crear el job; el aviso `Command moved to
        // the background…PID: N` sale de ese mismo registro, no del
        // stdout). Sin metadata.pid no hay evidencia fiable: no se
        // registra nada y el kill sigue bloqueado (fail-closed). El texto
        // nunca se parsea como evidencia.
        const res = event.result || {};
        const md = res.metadata || {};
        const outObj = res.output || {};
        const pidMd = md.pid !== undefined ? md.pid : outObj.pid;
        const notice = Array.isArray(res.content)
          ? res.content.map((p) => (p && p.text) || "").join("\n")
          : String((res.content && res.content[0] && res.content[0].text) || "");
        if ((event.input && event.input.background === true) || /moved to the background/i.test(notice)) {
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
export default createGuard(process.cwd());
