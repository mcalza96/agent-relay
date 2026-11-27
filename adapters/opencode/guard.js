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
import { execSync, execFileSync } from "node:child_process";
import { appendFileSync, existsSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "../lib/gestion.js";
import { relayCmdPara } from "../lib/relay.js";
import { enforceMensajeBuzon, enforcePmSession, enforcePublicarSoloDueno, enforceMergearSoloPo, enforceSesionRelevada, enforceSesionSoloPo, enforceSkillInstalada, enforceStatusSoloStatuspy, logBloqueo, rolPregunta as rolPreguntaRegla, shellSegments } from "../lib/shell_guard.js";
import { GIT_PLAZO_MS, TOPE_SERVIDORES, gitPaths, isGitBlocked, isLaunchctlBlocked, isLongCommand, isSubagentRolBlocked, nextServers, serverDir, serversIn, sharedCheckout, vencido } from "../lib/reglas_shell.js";


const SLEEP_UMBRAL = 5; // segundos, configurable por dueño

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
    const out = execSync("ps -A -o pid,ppid,command 2>/dev/null || ps -o pid,ppid,command -x 2>/dev/null || ps -o pid,ppid,command 2>/dev/null", { encoding: "utf8", timeout: GIT_PLAZO_MS });
    const map = new Map(); // pid -> {ppid, cmd}
    for (const line of out.split("\n")) {
      const m = line.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/);
      if (m) map.set(m[1], { ppid: m[2], cmd: m[3] });
    }
    return map;
  } catch (e) { throw new Error(`bloqueado: sin árbol de procesos no se verifica el kill (${vencido(e) ? "ps vencido" : e.message}). Reintenta.`); }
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

// memoria de PIDs lanzados por sesión (via tool.execute.after)
const launchedBySession = new Map(); // sessionID -> Set(pid)

export function crear(project) {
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
          enforceSesionRelevada(inboxRoot, event, projectDir);
          enforceStatusSoloStatuspy(inboxRoot, event);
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
          let rol = rolPreguntaRegla(event.sessionID || "unknown", projectDir, inboxRoot);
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
        enforcePmSession(inboxRoot, event, "opencode");
        enforceSkillInstalada(inboxRoot, event);
        enforceSesionSoloPo(inboxRoot, event, projectDir);
        enforceMensajeBuzon(inboxRoot, event);
        enforceSesionRelevada(inboxRoot, event, projectDir);
        enforcePublicarSoloDueno(inboxRoot, event, projectDir);
        enforceMergearSoloPo(inboxRoot, event, projectDir);
        enforceStatusSoloStatuspy(inboxRoot, event);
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
        if (!event.input.background && isLongCommand(cmd, event.input.workdir || projectDir, "opencode", "opencode")) {
          event.input = { ...event.input, background: true };
          logBloqueo(inboxRoot, sessionID, cmd, "segundo-plano");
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
export default crear(process.cwd());

// Aliases de nombres anteriores: los tests que importan esta ruta viven fuera de este ticket.
export const createGuard = crear;
export const rolPregunta = rolPreguntaRegla;
