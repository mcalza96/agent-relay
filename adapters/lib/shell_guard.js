import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, statSync } from "node:fs";
import { basename, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { devWorktree, raizGestion, sesionTokens } from "./gestion.js";
import { relayCmdPara } from "./relay.js";
import { enforceCopiaRepo, enforceEscrituraPrincipal, enforceEsperaVacia, enforceGit, enforceKill,
  enforceLaunchctl, enforceServidor, enforceSleep, enforceSubagenteRol,
} from "./reglas_shell.js";
import { enforceHarnessDev } from "./regla_harness_dev.js";
import { enforceSuiteDev } from "./regla_suite_dev.js";
import { enforceFilteredTests } from "./filtered_tests.js";

// Formato de `.bloqueos.log`: `fecha sid "cmd" regla [extra]`.
// El lector es `relay-observe` (`firmas/mod.rs`, `"([^"]*)"`): no entiende
// `\"`, así que el escritor no puede dejar ninguna `"` literal dentro del campo:
// la registra como `'`. La `\` se deja tal cual: el lector nunca deshace
// escapes y duplicarla partiría la clave de la firma en dos.
export function logBloqueo(root, sessionID, cmd, regla, extra = "") {
  try {
    if (!existsSync(root)) return; // never create a mailbox folder
    const logPath = join(root, ".bloqueos.log");
    const fecha = new Date().toISOString();
    const recortado = cmd.replace(/\s+/g, " ").slice(0, 120).replace(/\n/g, " ");
    const escapado = recortado.replace(/"/g, "'");
    const linea = `${fecha} ${sessionID} "${escapado}" ${regla}${extra ? " " + extra : ""}\n`;
    appendFileSync(logPath, linea, "utf8");
  } catch {}
}

export function shellSegments(cmd, fueraDeComillas = false) {
  const segments = [], words = [];
  let word = "", quote = null, started = false, conservarComillas = false;
  let anidado = null;
  // El comando (primer word del segmento) se lee aunque vaya entre comillas; solo se
  // descarta el texto entre comillas de los argumentos (M-2994 / R2). Excepción
  // (M-3014 / R3): el argumento entre comillas de `sh|bash|zsh -c` o `eval` es un
  // comando, no un dato; se analiza recursivamente con el mismo tokenizer.
  const esShell = w => /^(?:sh|bash|zsh)$/.test(basename(w));
  const comandoAnidado = () => fueraDeComillas && words.length > 0 &&
    (basename(words[0]) === "eval" || (esShell(words[0]) && words.includes("-c")));
  const conservar = () => !fueraDeComillas || (words.length === 0 && !started);
  const flush = () => { if (started) words.push(word); word = ""; started = false; };
  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i];
    if (anidado !== null) {
      if (c === "\\" && quote !== "'") anidado += c + (cmd[++i] || "");
      else if (c === quote) {
        quote = null;
        segments.push(...shellSegments(anidado, true));
        anidado = null;
      } else anidado += c;
    } else if (c === "\\" && quote !== "'") {
      const escaped = cmd[++i] || "";
      if (!quote || conservarComillas) { word += escaped; started = true; }
    } else if (quote) {
      if (c === quote) quote = null;
      else if (conservarComillas) word += c;
    } else if (c === '"' || c === "'") {
      if (comandoAnidado()) { flush(); anidado = ""; }
      else conservarComillas = conservar();
      quote = c;
      if (conservarComillas) started = true;
    } else if (/[;&|\n]/.test(c)) {
      flush(); segments.push(words.splice(0));
    } else if (/\s/.test(c)) flush();
    else { word += c; started = true; }
  }
  flush(); segments.push(words);
  return segments;
}

export function isDirectPmLaunch(cmd, binario = "") {
  const isPm = title => /^(?:PO$|PM-)/i.test(title || "");
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const cli = binario ? words.findIndex(word => basename(word) === binario) : -1;
    if (cli < 0 || words.slice(0, cli).some(word =>
      !/^(?:[\w]+=[\s\S]*|env|command|exec|sudo|nohup|\()$/.test(word))) continue;
    const args = words.slice(cli + 1);
    if (args.includes("run") && args.some((arg, i) =>
      (arg === "--title" && isPm(args[i + 1])) ||
      (arg.startsWith("--title=") && isPm(arg.slice("--title=".length))))) return true;
    if (!args.includes("api") || !(args.includes("session.create") ||
      (args.includes("POST") && args.includes("/api/session")))) continue;
    for (const [i, arg] of args.entries()) {
      const body = arg === "--data" || arg === "-d" ? args[i + 1] :
        arg.startsWith("--data=") ? arg.slice("--data=".length) : null;
      if (body) {
        try { if (isPm(JSON.parse(body).title)) return true; } catch {}
      }
    }
  }
  return false;
}

export function enforcePmSession(root, event, binario = "") {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isDirectPmLaunch(command, binario)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "pm-sesion-directa");
  throw new Error("bloqueado: pm-sesion-directa. Envía el encargo al buzón existente. " +
    "Usa relay wake --pm <inbox> <buzón> para comprobar su ID y registrar el alta o relevo.");
}


// 2026-11-18: «US$0,40» llegó al buzón como «US/bin/zsh,40». El shell expande $0..$9 dentro de
// comillas dobles antes de que `relay inbox` vea el texto, y $1..$9 vacíos desaparecen sin rastro: solo
// aquí, con el comando aún sin expandir, se puede frenar. Lo que va tras «<<» es un heredoc: fuera.
export function isMensajeConDolarExpandido(cmd) {
  const linea = cmd.split("<<")[0];
  if (!shellSegments(linea).some(words => {
    const i = words.findIndex(word => {
      const base = basename(word);
      return base === "relay";
    });
    if (i < 0) return false;
    // ESTRUCTURA-ENTRADA-UNICA: `relay inbox send|reply` manda el texto con
    // expansión del shell; el guard aplica la misma regla que antes.
    return words[i + 1] === "inbox" && ["send", "reply"].includes(words[i + 2]);
  })) return false;
  let quote = null;
  for (let i = 0; i < linea.length; i++) {
    const c = linea[i];
    if (c === "\\" && quote !== "'") i++;
    else if (quote === "'") { if (c === "'") quote = null; }
    else if (c === "'" && !quote) quote = "'";
    else if (c === '"') quote = quote ? null : '"';
    else if (c === "$" && /\d/.test(linea[i + 1] || "")) return true;
  }
  return false;
}

export function enforceMensajeBuzon(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isMensajeConDolarExpandido(command)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "mensaje-dolar");
  throw new Error("bloqueado: mensaje-dolar. El shell reemplaza $0..$9 antes de que `relay inbox` vea el " +
    "mensaje («US$0,40» llegaba como «US/bin/zsh,40»). Pon el mensaje entre comillas simples " +
    "('US$0,40') o escapa el signo (\\$).");
}


// 2026-11-13: dos veces un PO cumplió «actualiza la skill» con reset --hard y mv sobre la copia
// instalada, y se llevó trabajo sin commit de otra sesión. Se actualiza solo avanzando.
const SKILL_INSTALADA = /skills\/(?:scrum-kanban-agents|agent-relay)(?![\w-])/;
const DESTRUCTIVO = /\bgit\b[^;&|\n]*\b(?:reset\s+--hard|checkout\s+(?:-f\b|--\s|\.(?:\s|$))|restore\b|clean\b|stash\b)|(?:^|[\s;&|(])(?:mv|rm)\s/;

// GUARD-SKILL-SEGMENTO (2026-11-24): la regla se evalúa por segmento. Antes se
// bloqueaba si el comando ENTERO traía un destructivo en cualquier segmento y la
// ruta de la skill en cualquier otro (falso positivo M-1161: `rm -rf inbox` del
// dev encadenado con `relay dev_worktree entregar` de la skill). Ahora bloquea solo
// si el MISMO segmento es destructivo y apunta a la skill, o si el workdir
// (efectivo) es la skill y el segmento es destructivo. Un `cd <skill>` mueve el
// workdir efectivo de los segmentos siguientes (`cd S && git checkout -- .`
// sigue bloqueado). La detección de destructivo ignora el texto entrecomillado
// (vía shellSegments con fueraDeComillas); la de la ruta usa el segmento crudo
// para no perder rutas entre comillas (`rm -rf "<skill>/x"`).
function segmentosCrudos(cmd) {
  const segs = [];
  let actual = "", quote = null;
  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i];
    if (c === "\\" && quote !== "'") { actual += c + (cmd[i + 1] ?? ""); i++; continue; }
    else if (quote) { actual += c; if (c === quote) quote = null; }
    else if (c === '"' || c === "'") { quote = c; actual += c; }
    else if (/[;&|\n]/.test(c)) { segs.push(actual); actual = ""; }
    else actual += c;
  }
  segs.push(actual);
  return segs;
}

export function segmentoSkillDisparado(cmd, workdir = "") {
  let enSkill = SKILL_INSTALADA.test(workdir || "");
  for (const crudo of segmentosCrudos(cmd)) {
    const texto = crudo.trim();
    if (!texto) continue;
    const destructivo = shellSegments(crudo, true)
      .some(words => DESTRUCTIVO.test(words.join(" ")));
    if (destructivo && (SKILL_INSTALADA.test(crudo) || enSkill))
      return texto.slice(0, 120);
    const palabras = shellSegments(crudo, false)[0] || [];
    if (palabras.length > 1 && basename(palabras[0]) === "cd")
      enSkill = palabras.slice(1).some(a => SKILL_INSTALADA.test(a));
  }
  return null;
}

export function enforceSkillInstalada(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  const segmento = segmentoSkillDisparado(command, event.input?.workdir || "");
  if (segmento === null) return;
  logBloqueo(root, event.sessionID || "unknown", command, "skill-instalada");
  throw new Error(`bloqueado: skill-instalada (segmento: "${segmento.replace(/"/g, "'")}"). ` +
    "La copia instalada de la skill se actualiza solo con `relay skill_al_dia`: " +
    "compila, publica el binario del nuevo HEAD y avisa si falla. " +
    "Ningún otro comando sobre esa copia. Los cambios locales son trabajo de otra " +
    "sesión: no los borres, muevas ni resetees; avisa al dueño.");
}


// STATUS-SOLO-STATUSPY (2026-11-24, candado complemento de GESTION-COMMITEADA):
// el tablero es una vista generada por el binario `relay` (cabecera
// «generated by relay: do not edit»): las decisiones a mano son eventos
// (`ticket.decidido` vía `relay status marcar`) y el estado vivo se deriva.
// La red real que recupera lo que se pierde es GESTION-COMMITEADA; aquí solo
// se frena la escritura directa a `epic-*/STATUS.md` con Edit, Write o un
// shell que redirija / abra para escribir / haga `sed -i`. La regla vive UNA
// vez, junto a DESTRUCTIVO: el guard de opencode y el hook PreToolUse de
// claude la llaman con el mismo evento.
// Detección por patrón (límite declarado en el ticket): no interpreta el shell,
// solo sus segmentos; menciones y lecturas (cat, grep, sed -n) pasan.
const RUTA_STATUS = /(?:^|\/)epic-[^/\s"'`<>|;&]+?\/STATUS\.md$/;

export function esRutaStatus(path) {
  return RUTA_STATUS.test(String(path || "").replace(/\\/g, "/"));
}

function rutasStatus(texto) {
  const fx = /epic-[^\s"'`<>|;&]+?\/STATUS\.md/g;
  return [...String(texto).matchAll(fx)].map(m => m[0]);
}

// Devuelve el fragmento que disparó, o null. `relay status` es la única excepción:
// su invocación se permite, pero una redirección propia a un STATUS sí se frena.
export function statusSoloStatuspy(cmd, workdir = "") {
  const efectivo = String(cmd || "").split("<<")[0];
  for (const palabras of shellSegments(efectivo)) {
    const texto = palabras.join(" ");
    if (!rutasStatus(texto).length) continue;
    const recorte = texto.slice(0, 120);
    for (const m of texto.matchAll(/(?:^|\s)(?:&?\d*)?>>?\s*([^\s;&|]+)/g)) {
      if (rutasStatus(m[1]).length) return recorte;
    }
    const bases = palabras.map(w => basename(w));
    const esTablero = (bases.includes("relay") && palabras.includes("status"));
    if (esTablero) continue;
    if (bases.includes("tee")) return recorte;
    if (bases.includes("sed") && palabras.some(w => /(?:^|\s)-[^\s]*i/.test(w))) return recorte;
    if (/\bopen\s*\(/.test(texto) && /['"][wax+]+['"]/.test(texto)) return recorte;
    if (/\.(?:write_text|write_bytes|write)\s*\(/.test(texto)) return recorte;
  }
  return null;
}

export function statusSoloStatuspyEvento(event) {
  const tool = String(event?.tool || "").toLowerCase();
  if (tool === "write" || tool === "edit") {
    const path = event.input?.path || event.input?.filePath || event.input?.file_path;
    return esRutaStatus(path) ? String(path) : null;
  }
  if (tool === "shell" || tool === "bash") {
    return statusSoloStatuspy(event.input?.command || "", event.input?.workdir || "");
  }
  return null;
}

// La traducción del payload del hook PreToolUse vive en el adapter que lo instala
// (adapters/<familia>/hook.js): esta biblioteca no nombra ningún harness.

export function enforceStatusSoloStatuspy(root, event) {
  const disparo = statusSoloStatuspyEvento(event);
  if (disparo === null) return;
  logBloqueo(root, event.sessionID || "unknown", String(disparo), "status-solo-statuspy");
  throw new Error(`bloqueado: status-solo-statuspy (${disparo.replace(/"/g, "'")}). ` +
    "El tablero es una vista generada («generated by relay: do not edit»); " +
    "`pending`/`in progress`/`reported`/`closed` se derivan de los recibos; a mano solo " +
    "`relay status marcar <raíz> <ticket> deferred|dropped|returned`. Un dev no edita el tablero. " +
    "La red para recuperar lo que se pierda es GESTION-COMMITEADA.");
}


// 2026-11-13: el dev de SIM-289 firmó una cookie de sesión del dueño con el secreto de auth y
// sacó capturas contra producción; otros cinco scripts captura-*.ts hacían lo mismo. Un dev no
// verifica con login: lo hace el supervisor, que levanta un localhost para el dueño. Se mira el
// comando y cada archivo que nombra, porque `npx tsx scripts/captura.ts` no dice la cookie.
// SIN-QUESTION (2026-11-20, devolución F1): ni un dev ni una sesión con buzón pregunta al humano con `question`;
// preguntan por buzón. La identidad no depende del registro de sesiones:
// worktree dev o `AGENT_RELAY_BUZON=PM-*`. Todo lo demás (PO, sesión fuera de
// relay, dueño interactivo) pasa. Nunca el título de la sesión.
export function rolPregunta(sessionID, projectDir, inboxRoot) {
  try { if (devWorktree(projectDir)) return { rol: "dev", detalle: "worktree-dev" }; } catch {}
  if (/^PM-/.test((process.env.AGENT_RELAY_BUZON || "").trim()))
    return { rol: "pm", detalle: "AGENT_RELAY_BUZON" };
  return { rol: null, detalle: null };
}

export function sesionToken(cmd, workdir, tokens) {
  if (!tokens.length) return null;
  const textos = [cmd];
  for (const words of shellSegments(cmd.split("<<")[0])) {
    for (const word of words) {
      try {
        const path = resolve(workdir, word);
        const st = statSync(path);
        if (st.isFile() && st.size < 1_000_000) textos.push(readFileSync(path, "utf8"));
      } catch {}
    }
  }
  return tokens.find(token => textos.some(texto => texto.includes(token))) || null;
}

export function enforceSesionSoloPo(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const dev = devWorktree(projectDir);
  if (!dev) return;
  const command = event.input?.command || "";
  const token = sesionToken(command, event.input?.workdir || projectDir, sesionTokens(dev.project));
  if (!token) return;
  logBloqueo(root, event.sessionID || "unknown", command, "sesion-solo-po", token);
  throw new Error(`bloqueado: sesion-solo-po (${token}). Un dev no verifica con login ni con ` +
    "cookies firmadas o cuentas de prueba. Entrega código, tsc y tests, y lista en tu reporte qué hay " +
    "que mirar con sesión: el supervisor levanta un localhost para el dueño.");
}

// SESION-RELEVADA (2026-11-20): una sesión con buzón reemplazada no puede seguir
// actuando. Si la sesión no es la registrada para su buzón, se bloquea lo que
// muta estado; la lectura sigue permitida para que explique qué pasó. La
// identidad y el registro viven en el núcleo (`relay inbox relevada`:
// registro + AGENT_RELAY_BUZON + título + lecturas); aquí solo el clasificador de
// comandos.
export function esComandoRelevadaBloqueable(cmd) {
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const args = [...words];
    while (args.length && /^\w+=/.test(args[0])) args.shift();
    if (!args.length) continue;
    if (/(^|\s)--(help|version)\b/.test(args.join(" "))) continue;
    const prog = args[0].split("/").pop();
    const resto = args.slice(1);
    if (prog === "git") {
      // `git -C dir push`: salta globales con valor como isGitBlocked.
      let j = 0;
      while (j < resto.length && resto[j].startsWith("-"))
        j += (resto[j] === "-C" || resto[j] === "-c") ? 2 : 1;
      if (resto[j] === "push") return true;
      continue;
    }
    const pos = resto.filter(w => !w.startsWith("-"));
    let modulo = null, sub = null;
    // T-SESION: wake --pm que registra se evalúa con sus flags (el --pm
    // de estado no es posicional), antes de que la cadena de abajo descarte
    // sus formas por base desconocida.
    if (esWakePmMutante(args)) return true;
    if (prog === "relay") {
      [modulo, sub] = pos;
    } else continue;
    // T-SESION: registrar da de alta la sesión en su harness (último
    // registro gana): una sesión vieja no puede re-registrarse.
    if (modulo === "inbox" && ["send", "ack", "lanzar", "registrar"].includes(sub)) return true;
    // T-SESION: dev_worktree muta (la lectura --help sale por el carve-out de arriba).
    if (modulo === "dev_worktree" && sub) return true;
  }
  return false;
}

// T-SESION (2026-11-21): relay wake --pm con --adoptar/--repo da de alta o
// reemplaza la sesión en el registro (native wake_pm::configurar): una sesión
// vieja no puede re-registrarse (E5: gana el último registro). Sin esos
// flags solo lista estado y pasa, como inbox read. --reemplazar solo no
// muta: sin --adoptar/--repo el parser lo rechaza antes de tocar nada.
function esWakePmMutante(args) {
  const prog = args[0].split("/").pop();
  let i = 1;
  if (prog === "relay") {
    if (args[1] !== "wake") return false;
    i = 2;
  } else return false;
  const flags = args.slice(i).filter(w => w.startsWith("--")).map(w => w.split("=")[0]);
  return flags.includes("--pm") && (flags.includes("--adoptar") || flags.includes("--repo"));
}

// DIST-PUBLICAR-R2: solo el dueño publica releases: ningún agente corre
// `gh release create`. `gh release view` (lectura) y mencionarlo (echo) pasan.
export function isPublicarBlocked(cmd) {
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const args = [...words];
    while (/^\w+=/.test(args[0] || "")) args.shift();
    if (!args.length) continue;
    if (args[0] === "gh" && args[1] === "release" && args[2] === "create") return true;
  }
  return false;
}

function bajoGestion(path, projectDir) {
  try {
    const g = raizGestion(projectDir);
    const abs = resolve(projectDir, path);
    return abs === g || abs.startsWith(g + "/");
  } catch { return false; }
}

// SESION-RELEVADA: one native query (`relay inbox relevada`: registry + title +
// bounded read lookup) per mutating command, no cache anywhere. R3 removed
// the R2 per-session cache: its fingerprint folded per-message counters, so
// every command in a working session missed and paid the full fold anyway,
// while the 120 s timeout held every mutating command ~23 s when the query
// was slow. The query itself is now bounded (it never folds the transcript),
// so the 10 s timeout fits with margin. Single point for both callers
// (enforce + question): returns the output, or null on failure.
const RELEVADA_TIMEOUT_MS = 10000;

function queryRelevada(root, sessionID) {
  try {
    const relay = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    return execFileSync(relay, ["inbox", "relevada", root, "--sesion", sessionID],
      { encoding: "utf8", timeout: RELEVADA_TIMEOUT_MS, stdio: ["ignore", "pipe", "pipe"] }).trim();
  } catch {
    return null;
  }
}

export function enforceSesionRelevada(root, event, projectDir) {
  const sessionID = event.sessionID || "unknown";
  let etiqueta;
  if (event.tool === "write" || event.tool === "edit") {
    const path = event.input?.path || event.input?.filePath;
    if (!path || !bajoGestion(path, projectDir)) return;
    etiqueta = path;
  } else if (event.tool === "shell" || event.tool === "bash") {
    const command = event.input?.command || "";
    if (!command || !esComandoRelevadaBloqueable(command)) return;
    etiqueta = command;
  } else return;
  if (devWorktree(projectDir)) return; // devs: sin cambios
  // La comparación vive en Python. Si la consulta falla (sin buzón, sin
  // python), la regla se abstiene y las demás siguen: nunca convierte un
  // comando bloqueado por otra regla en permitido.
  const salida = queryRelevada(root, sessionID);
  if (salida === null) {
    logBloqueo(root, sessionID, etiqueta, "error-plugin", "sesion-relevada");
    return;
  }
  const m = salida.match(/^relevada\s+(\S+)\s+(\S+)/);
  if (!m) return;
  logBloqueo(root, sessionID, etiqueta, "sesion-relevada", m[1]);
  throw new Error(`bloqueado: sesion-relevada (${m[1]}). Esta sesión fue reemplazada: ` +
    `la vigente para ${m[1]} es ${m[2]}. Cierra esta sesión y sigue en la vigente. ` +
    `La lectura sigue permitida (\`relay inbox read <inbox> ${m[1]}\`) para explicar qué pasó; ` +
    `lo que muta estado (send/ack/lanzar/registrar, wake --pm que registra, ` +
    `dev_worktree que muta, git push, escrituras en gestión) está bloqueado.`);
}

// PO-TECNICO: punto único de edición del buzón del rol (el binario `relay`).
// Se resuelve una vez por proceso y se cachea; si no se puede resolver se
// devuelve null y esPO es falso (el guard nunca bloquea por una duda).
let _poBuzon;
function poBuzon(root) {
  if (_poBuzon !== undefined) return _poBuzon;
  _poBuzon = null;
  try {
    const relay = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    const argv = root ? ["config", "gate-values", root] : ["config", "gate-values"];
    const salida = execFileSync(relay, argv,
      { encoding: "utf8", timeout: 20000, stdio: ["ignore", "pipe", "pipe"] }).trim();
    const po = JSON.parse(salida).po;
    if (typeof po === "string" && po) _poBuzon = po;
  } catch {}
  return _poBuzon;
}

// Supervisor mailbox for the commands a block prints. When the config cannot
// be read, `PO`: the role alias `relay inbox send` resolves by itself.
export function buzonSupervisor(root) {
  return poBuzon(root) ?? "PO";
}

// Arguments of the `relay inbox send` a block prints, ready to copy: the
// supervisor's mailbox and the sender's own (a dev writes as `dev-<ticket>`).
export function envioAlSupervisor(root, projectDir, buzon, texto) {
  const id = devWorktree(projectDir)?.id;
  const de = id ? `dev-${id.split("--")[0]}`
    : buzon || (process.env.AGENT_RELAY_BUZON || "").trim() || "<tu buzón>";
  return ["inbox", "send", root, "--to", buzonSupervisor(root), "--from", de, `"${texto}"`];
}

// SOLO-DUENO-CON-PREFIJO: un solo lector para los comandos reservados
// al dueño (`relay away on`, `relay maqueta aprobar`) y al supervisor o
// al dueño (`relay dev_worktree mergear`): dice si una orden de shell ejecuta
// `relay <subcomando> <acción>`, reconociéndola detrás de asignaciones,
// `python`/`python3`, palabras de shell que preceden a una orden (`if`,
// `then`, `elif`, `else`, `while`, `until`, `do`, `{`) y envoltorios que
// ejecutan otro comando (`env`, `command`, `exec`, `sudo`, `nohup`, `nice`,
// `time`, `timeout`, `xargs`, `setsid`) —solos,
// encadenados o con sus opciones y valores— y `bash -c "…"`/`sh -c "…"`,
// leyendo la orden que llevan dentro. Nombrar el comando sin ejecutarlo
// (`echo relay away on`, un texto entre comillas) no cuenta: solo vale la
// posición del comando que se ejecuta de verdad en cada segmento.
function saltarOpciones(args, i, conValorCorta, conValorLarga) {
  while (i < args.length) {
    const w = args[i];
    if (w === "--") return i + 1;
    if (!w.startsWith("-")) break;
    if (w.startsWith("--")) {
      const eq = w.indexOf("=");
      const nombre = eq >= 0 ? w.slice(0, eq) : w;
      i += eq < 0 && conValorLarga.has(nombre) ? 2 : 1;
      continue;
    }
    let consumeSiguiente = false;
    for (let j = 1; j < w.length; j++) {
      if (conValorCorta.has(w[j])) { consumeSiguiente = j === w.length - 1; break; }
    }
    i += consumeSiguiente ? 2 : 1;
  }
  return i;
}

const ENVOLTORIOS_RELAY = {
  env: { corta: new Set("uCS"), larga: new Set(["--unset", "--chdir", "--split-string", "--argv0"]) },
  exec: { corta: new Set("a"), larga: new Set() },
  sudo: { corta: new Set("ughptCDRTU"), larga: new Set(["--user", "--group", "--host", "--prompt", "--type", "--close-from", "--chdir", "--role", "--timeout"]) },
  nice: { corta: new Set("n"), larga: new Set(["--adjustment"]) },
  time: { corta: new Set("fo"), larga: new Set(["--format", "--output"]) },
  timeout: { corta: new Set("ks"), larga: new Set(["--kill-after", "--signal"]) },
  setsid: { corta: new Set(""), larga: new Set() },
  xargs: { corta: new Set("adEILnPsJRS"), larga: new Set(["--arg-file", "--delimiter", "--max-lines", "--max-args", "--max-procs", "--max-chars", "--process-slot-var"]) },
};

function esRelayEn(args, i, subcomando, accion) {
  return i < args.length && /^relay(\.py)?$/.test(basename(args[i] || "")) &&
    args[i + 1] === subcomando && args[i + 2] === accion;
}

function especificacionEnv(args, i) {
  // Busca -S/--split-string recorriendo las opciones como saltarOpciones:
  // salta los valores de -u/-C/--unset/--chdir/--argv0 (separados o
  // pegados) y lee las cortas agrupadas; el resto tras la S es la orden.
  for (let j = i + 1; j < args.length; j++) {
    const o = args[j];
    if (o === "--" || !o.startsWith("-")) return null;
    if (o.startsWith("--")) {
      const eq = o.indexOf("=");
      const nombre = eq >= 0 ? o.slice(0, eq) : o;
      if (nombre === "--split-string") return eq >= 0 ? o.slice(eq + 1) : (args[j + 1] ?? null);
      if (eq < 0 && (nombre === "--unset" || nombre === "--chdir" || nombre === "--argv0")) j++;
      continue;
    }
    for (let k = 1; k < o.length; k++) {
      if (o[k] === "S") return k < o.length - 1 ? o.slice(k + 1) : (args[j + 1] ?? null);
      if (o[k] === "u" || o[k] === "C") {
        if (k === o.length - 1) j++; // el valor es la palabra siguiente
        break; // el resto del grupo, si lo hay, es el valor
      }
    }
  }
  return null;
}

function ejecutaRelayEnSegmento(words, subcomando, accion) {
  const args = [...words];
  let i = 0;
  while (i < args.length) {
    let w = args[i];
    if (w.startsWith("(")) {
      if (w === "(") { i++; continue; }
      args[i] = w.replace(/^\(+/, "");
      w = args[i];
    }
    if (w === "!") { i++; continue; }
    if (/^(?:if|then|elif|else|while|until|do|\{)$/.test(w)) { i++; continue; }
    if (/^\w+=/.test(w)) { i++; continue; }
    const base = basename(w);
    if (/^python3?$/.test(base)) {
      // `python relay.py …`: tras python solo vale el relay inmediato.
      return esRelayEn(args, i + 1, subcomando, accion);
    }
    if (base === "bash" || base === "sh" || base === "zsh") {
      let j = i + 1, interior = null;
      while (j < args.length) {
        const o = args[j];
        if (o === "--") break;
        if (/^-[a-zA-Z]*c$/.test(o)) { interior = args[j + 1]; break; }
        if (o === "-o" || o === "-O") { j += 2; continue; }
        if (o.startsWith("-")) { j++; continue; }
        break;
      }
      return interior != null && ejecutaRelay(interior, subcomando, accion);
    }
    if (base === "command") {
      // `command -v|-V …` solo nombra el comando: no lo ejecuta.
      let j = i + 1, soloNombra = false;
      while (j < args.length && args[j].startsWith("-") && args[j] !== "--") {
        if (/^-.*[vV]/.test(args[j])) soloNombra = true;
        j++;
      }
      if (soloNombra) return false;
      i = args[j] === "--" ? j + 1 : j;
      continue;
    }
    if (base === "nohup") { i += args[i + 1] === "--" ? 2 : 1; continue; }
    const cfg = ENVOLTORIOS_RELAY[base];
    if (!cfg) break;
    if (base === "env") {
      // `env -S "<orden>"`: la especificación misma es la orden a leer.
      const spec = especificacionEnv(args, i);
      if (spec != null) return ejecutaRelay(spec, subcomando, accion);
    }
    i = saltarOpciones(args, i + 1, cfg.corta, cfg.larga);
    if (base === "timeout") {
      if (i >= args.length) return false; // sin duración no hay comando
      i++; // la duración: el comando ejecutado es la palabra siguiente
    }
  }
  return esRelayEn(args, i, subcomando, accion);
}

export function ejecutaRelay(cmd, subcomando, accion) {
  return shellSegments((cmd || "").split("<<")[0])
    .some(words => ejecutaRelayEnSegmento(words, subcomando, accion));
}

// MERGE-URGENTE-NOCHE: la ventana `away` la abre solo el dueño, desde su
// terminal (o con `!`, que no pasa por el guard): ninguna sesión de agente,
// PO incluido, se da autonomía a sí misma.
export function isAwayOn(cmd) {
  return ejecutaRelay(cmd, "away", "on");
}

export function enforceAwayOwnerOnly(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isAwayOn(command)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "away-owner-only");
  throw new Error("bloqueado: away-owner-only. Only the owner opens the away window, " +
    "from his own terminal: `relay away on <inbox> --until HH:MM`.");
}

// MAQUETA-ANTES-DE-LANZAR: aprobar una maqueta la puede solo el dueño,
// desde su terminal (o con `!`, que no pasa por el guard): ninguna sesión
// de agente aprueba la maqueta contra la que va a construir, la misma
// protección que `away on`.
export function isMaquetaAprobar(cmd) {
  return ejecutaRelay(cmd, "maqueta", "aprobar");
}

export function enforceMaquetaAprobarSoloDueno(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isMaquetaAprobar(command)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "maqueta-aprobar-solo-dueno");
  throw new Error("bloqueado: maqueta-aprobar-solo-dueno. Only the owner approves a maqueta, " +
    "from his own terminal: `relay maqueta aprobar <gestion> maquetas/<archivo>.html`.");
}

export function enforcePublicarSoloDueno(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isPublicarBlocked(command)) return;
  const rol = rolPregunta(event.sessionID || "unknown", projectDir, root);
  // DIST-PUBLICAR-R3: «solo el dueño publica» incluye al PO con buzón
  // (rolPregunta no lo reconoce y lo usan otras reglas: no se toca).
  const po = poBuzon(root);
  const esPO = po !== null && (process.env.AGENT_RELAY_BUZON || "").trim() === po;
  if (rol.rol !== "dev" && rol.rol !== "pm" && !esPO) return;
  const nombre = rol.rol ?? "po";
  const detalle = rol.detalle ?? "AGENT_RELAY_BUZON";
  logBloqueo(root, event.sessionID || "unknown", command, "publicar-solo-dueno", detalle);
  const pedir = esPO ? "pídeselo al dueño" : "pide por buzón con " +
    `\`relay ${envioAlSupervisor(root, projectDir, rol.buzon, "[bloqueo] <qué release y por qué>").join(" ")}\``;
  throw new Error(`bloqueado: publicar-solo-dueno (${nombre}, ${detalle}). Solo el dueño ` +
    `publica releases. Si hace falta un release, ${pedir} y sigue con otro encargo.`);
}

export function isMergearCommand(cmd) {
  return ejecutaRelay(cmd, "dev_worktree", "mergear");
}

export function enforceMergearSoloPo(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isMergearCommand(command)) return;
  const rol = rolPregunta(event.sessionID || "unknown", projectDir, root);
  if (rol.rol !== "dev" && rol.rol !== "pm") return;
  logBloqueo(root, event.sessionID || "unknown", command, "mergear-solo-po", rol.detalle);
  throw new Error(`bloqueado: mergear-solo-po (${rol.rol}, ${rol.detalle}). Solo el supervisor o el dueño ejecuta mergear.`);
}

// SONDEO (12-12): repetir la misma consulta de estado sin novedad es sondear.
// La decisión vive en el binario (`relay inbox sondeo`); si falla, se abstiene.
export function enforceSondeo(root, event) {
  const command = event?.input?.command || "";
  if (!command) return;
  const sessionID = event.sessionID || "unknown";
  let salida;
  try {
    const relay = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    salida = execFileSync(relay, ["inbox", "sondeo", root, "--sesion", sessionID, "--comando", command],
      { encoding: "utf8", timeout: 5000, stdio: ["ignore", "pipe", "pipe"] }).trim();
  } catch {
    return;
  }
  const m = salida.match(/^sondeo\s+(\d+)/);
  if (!m) return;
  logBloqueo(root, sessionID, command, "sondeo", `${m[1]}s`);
  throw new Error(`bloqueado: sondeo (misma consulta hace ${m[1]} s, sin novedad desde entonces). ` +
    `No sondees ni narres la espera: termina el turno. El buzón te despierta cuando algo cambie ` +
    `(mensaje, entrega, gate, merge); nadie lee el texto entre turnos.`);
}

// Reglas de shell movidas desde el guard: se llaman solo desde el despachante.

function sesionPmReclamado(root, sessionID) {
  const salida = queryRelevada(root, sessionID);
  if (salida === null) return null;
  const m = salida.match(/^(relevada|vigente)\s+(PM-[\w.-]+)/);
  return m ? { estado: m[1], buzon: m[2] } : null;
}

// PO según el registro de roles que usan las reglas de rol de este módulo.
export function esSesionPo(root) {
  const po = poBuzon(root);
  return po !== null && (process.env.AGENT_RELAY_BUZON || "").trim() === po;
}

export function enforceQuestion(root, event, projectDir) {
  if (event?.tool !== "question") return;
  let rol = rolPregunta(event.sessionID || "unknown", projectDir, root);
  if (rol.rol !== "dev" && rol.rol !== "pm") {
    const pm = sesionPmReclamado(root, event.sessionID || "unknown");
    if (pm) rol = { rol: "pm", detalle: `${pm.estado}:${pm.buzon}`, buzon: pm.buzon };
  }
  if (rol.rol !== "dev" && rol.rol !== "pm") return;
  logBloqueo(root, event.sessionID || "unknown", "question", "question", rol.detalle);
  const ancla = fileURLToPath(new URL("../../bin/relay", import.meta.url));
  const [rcmd, ...rargs] = relayCmdPara(ancla,
    ...envioAlSupervisor(root, projectDir, rol.buzon, "[bloqueo] <tu pregunta>"));
  throw new Error(`bloqueado: question (${rol.rol}, ${rol.detalle}). Ni un dev ni una ` +
    `sesión con buzón pregunta al humano: pregunta por buzón con \`${[rcmd, ...rargs].join(" ")}\` y termina ` +
    `el turno; te responden por buzón y el wake te despierta. Si solo esperabas un comando ` +
    `largo, no preguntes: ya corre en segundo plano (background: true) y el runtime te avisa al terminar, ` +
    `no lo sondees.`);
}

// GUARD-PUERTO: despachante único. No define reglas ni copia texto: delega en
// los `enforce*` en el mismo orden para todos los harness. El nombre no empieza
// con `enforce` a propósito.
// LECTURA-ACOTADA (12-12): 583 lecturas de dev de más de 8k chars sin `limit`
// pesaban 245M de cache read al día (21% de los devs): cada una queda en el
// contexto hasta la compactación. Un `read` sin `limit` lee hasta
// LECTURA_LIMITE líneas; el harness avisa que el archivo sigue y el agente
// pide el resto con `offset`. Un `limit` explícito se respeta.
export const LECTURA_LIMITE = 300;

export function acotarLectura(event) {
  if (event?.tool !== "read" || !event.input || typeof event.input !== "object") return;
  if (event.input.limit !== undefined && event.input.limit !== null) return;
  event.input = { ...event.input, limit: LECTURA_LIMITE };
}

// LECTURA-ACOTADA: the nucleus decides (`relay lectura decidir --sesion
// --archivo [--offset] [--limit]`), the hook only forwards its verdict —
// no policy is copied here, so every harness enforces the same rule. Only
// dev worktrees are gated (like `enforceSuiteDev`): the main
// checkout keeps the old cap. Fail-open: a spawn error, a timeout, or any
// output without a `bloqueado:` line lets the read through (the cap above
// still applies as a backstop).
export function enforceBoundedRead(root, event, projectDir, ejecutar = null) {
  if (event?.tool !== "read" || !event.input || typeof event.input !== "object") return;
  if (!devWorktree(projectDir)) return;
  const archivo = String(event.input.filePath || event.input.file_path || event.input.path || "").trim();
  if (!archivo) return;
  const args = ["lectura", "decidir",
    "--sesion", event.sessionID || "unknown", "--archivo", archivo];
  for (const [flag, valor] of [["--offset", event.input.offset], ["--limit", event.input.limit]]) {
    if (valor !== undefined && valor !== null && String(valor) !== "") args.push(flag, String(valor));
  }
  let veredicto = "";
  try {
    veredicto = String((ejecutar || ((a) => ejecutarRelayLectura(projectDir, a)))(args) || "").trim();
  } catch { return; }
  if (!veredicto.startsWith("bloqueado:")) return;
  const regla = (veredicto.match(/^bloqueado:\s*([^\s(]+)/) || [])[1] || "lectura-acotada";
  logBloqueo(root, event.sessionID || "unknown", `read ${archivo}`, regla);
  throw new Error(veredicto);
}

function ejecutarRelayLectura(projectDir, args) {
  try {
    const ancla = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    const cmd = relayCmdPara(ancla, ...args);
    const res = spawnSync(cmd[0], cmd.slice(1), {
      encoding: "utf8", timeout: 15000, cwd: projectDir, maxBuffer: 1024 * 1024,
    });
    if (res.error) return "";
    return String(res.stdout || "");
  } catch { return ""; }
}

// ESCANEO-ACOTADO: the nucleus decides (`relay scan decidir --comando
// --worktree`), the hook only forwards its verdict — no command list lives
// here, so every harness enforces the same rule. Only dev worktrees are
// gated (like `enforceSuiteDev`): the main checkout passes.
// Fail-open: a spawn error, a timeout, or any output without a
// `bloqueado:` line lets the shell command through.
export function enforceUnboundedScan(root, event, projectDir, ejecutar = null) {
  if (event?.tool !== "shell" && event?.tool !== "bash") return;
  if (!devWorktree(projectDir)) return;
  const command = String(event.input?.command || "");
  if (!command.trim()) return;
  const args = ["scan", "decidir", "--comando", command, "--worktree", projectDir || ""];
  let veredicto = "";
  try {
    veredicto = String((ejecutar || ((a) => ejecutarRelayScan(projectDir, a)))(args) || "").trim();
  } catch { return; }
  if (!veredicto.startsWith("bloqueado:")) return;
  const regla = (veredicto.match(/^bloqueado:\s*([^\s(]+)/) || [])[1] || "unbounded-scan";
  logBloqueo(root, event.sessionID || "unknown", command, regla);
  throw new Error(veredicto);
}

function ejecutarRelayScan(projectDir, args) {
  try {
    const ancla = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    const cmd = relayCmdPara(ancla, ...args);
    const res = spawnSync(cmd[0], cmd.slice(1), {
      encoding: "utf8", timeout: 15000, cwd: projectDir, maxBuffer: 1024 * 1024,
    });
    if (res.error) return "";
    return String(res.stdout || "");
  } catch { return ""; }
}

// MAPA-EXPLORACION: el adapter solo reenvía. Clasifica el evento (lectura
// u edición), llama a `relay mapa racha` —la cuenta vive en el núcleo— y,
// si devuelve texto, lo adjunta al resultado de la herramienta. Nunca
// bloquea ni lanza: cualquier fallo del núcleo deja la lectura intacta.
// CODEGRAPH-AL-BUSCAR: si la lectura es una búsqueda recursiva de un
// identificador, el símbolo viaja en `--simbolo` y el núcleo agrega la
// definición y los llamadores del índice.
// Solo sesiones dev (worktree de dev, como `rolPregunta`).
const LECTURA_SHELL = /^\s*(?:cat|head|tail|grep|rg|find|ls)\b|^\s*sed\s+-n\b/;

// Shell keywords that can precede a segment's program (`do grep …`,
// `then cat …`, `FOO=1 rg …`): they are not the program being read.
const SHELL_PREFIXES = new Set([
  "do", "then", "else", "elif", "if", "while", "until", "for", "in",
  "!", "time", "env", "command", "exec", "sudo", "nohup",
]);

// The segment without shell prefixes or `VAR=value` assignments: what
// remains starts at the real program (`do grep -rn Foo` -> `grep -rn Foo`).
function segmentProgram(words) {
  let i = 0;
  while (i < words.length &&
    (SHELL_PREFIXES.has(words[i]) || /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i]))) i++;
  return words.slice(i);
}

// Programs that only move the shell around (`cd <wt> && rg …`): they are
// not the read the segment performs, so they do not decide the class.
const CONTEXT_ONLY = new Set(["cd", "pushd", "popd"]);

// A command is a read when its first meaningful program is one, or when
// some segment is a recursive search (the `grep` inside a `for`). A pipe
// to `head` does not turn `cargo test | head` into a read.
function isShellRead(segments) {
  const words = segments.filter((w) => w.length);
  const first = words.find((w) => !CONTEXT_ONLY.has(basename(w[0])));
  if (first && LECTURA_SHELL.test(first.join(" "))) return true;
  return words.some((w) => patronRecursivo(w) !== null);
}

// CODEGRAPH-AL-BUSCAR: una búsqueda recursiva de un identificador es la
// señal de que el dev busca dónde vive algo. El adapter solo la reconoce y
// pasa el símbolo; el núcleo decide con qué índice (codegraph o mcview)
// contestarla. Nada de esto bloquea ni reemplaza el grep.
const BUSCADORES_RECURSIVOS = new Set(["grep", "rg"]);

// Opciones que consumen el argumento siguiente: sin saltarlas, `rg --type rust foo`
// tomaría `rust` por patrón.
const OPCIONES_CON_VALOR = new Set([
  "-A", "-B", "-C", "-m", "-f", "-g", "-t", "-T",
  "--include", "--exclude", "--exclude-dir", "--type", "--glob", "--color",
  "--context", "--after-context", "--before-context",
]);

// `foo`, `\bfoo\b` y `^foo$` son el mismo identificador; `foo.*`, `foo|bar`
// o `[a-z]` son regex y quedan como búsqueda normal.
export function identificadorDePatron(patron) {
  const limpio = String(patron || "").trim()
    .replace(/\\b/g, "").replace(/^\^/, "").replace(/\$$/, "");
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(limpio) ? limpio : null;
}

// El patrón de la búsqueda recursiva del segmento, o null. `grep` necesita
// -r/-R/--recursive; `rg` ya es recursivo. -e/--regexp nombra el patrón.
function patronRecursivo(words) {
  const programa = basename(words[0] || "");
  if (!BUSCADORES_RECURSIVOS.has(programa)) return null;
  let recursivo = programa === "rg";
  let patron = null;
  for (let i = 1; i < words.length; i++) {
    const w = words[i];
    if (w === "--") { patron = words[i + 1] ?? null; break; }
    if (w.startsWith("-") && w.length > 1) {
      if (programa === "grep" &&
        (/^-[A-Za-z]*[rR]/.test(w) || w === "--recursive" || w === "--dereference-recursive")) recursivo = true;
      if (w === "--files") return null;
      if (w === "-e" || w === "--regexp") { patron = words[i + 1] ?? null; break; }
      if (w.startsWith("--regexp=")) { patron = w.slice("--regexp=".length); break; }
      if (OPCIONES_CON_VALOR.has(w)) { i++; continue; }
      continue;
    }
    patron = w;
    break;
  }
  return recursivo ? patron : null;
}

export function clasificarLectura(event) {
  const tool = event?.tool;
  const input = event?.input || {};
  if (tool === "write" || tool === "edit")
    return { herramienta: "edit", objetivo: String(input.filePath || input.path || "") };
  if (tool === "read")
    return { herramienta: "read", objetivo: String(input.filePath || input.path || "") };
  if (tool === "grep") {
    const patron = String(input.pattern || "");
    return {
      herramienta: "grep",
      objetivo: [patron, input.path].filter(Boolean).join(" "),
      simbolo: identificadorDePatron(patron),
    };
  }
  if (tool === "glob")
    return { herramienta: "glob", objetivo: String(input.pattern || "") };
  if (tool === "shell" || tool === "bash") {
    const cmd = String(input.command || "");
    // CODEGRAPH-SIN-INDICE: every segment counts, not only the first:
    // `cd <wt> && rg Foo`, `rg Foo | head` and `for …; do grep -rn Foo; done`
    // are dev reads (and searches) too.
    const segments = shellSegments(cmd).map(segmentProgram);
    if (!isShellRead(segments)) return null;
    const clase = { herramienta: "shell-lectura", objetivo: cmd.trim().slice(0, 300) };
    for (const words of segments) {
      const simbolo = identificadorDePatron(patronRecursivo(words));
      if (simbolo) { clase.simbolo = simbolo; break; }
    }
    return clase;
  }
  return null;
}

function adjuntarTextoAResultado(resultado, nota) {
  if (typeof resultado === "string") return resultado ? `${resultado}\n${nota}` : nota;
  if (!resultado || typeof resultado !== "object") return resultado;
  if (Array.isArray(resultado.content)) {
    resultado.content.push({ type: "text", text: nota });
    return resultado;
  }
  if (typeof resultado.output === "string") {
    resultado.output = resultado.output ? `${resultado.output}\n${nota}` : nota;
    return resultado;
  }
  if (typeof resultado.content === "string") {
    resultado.content = resultado.content ? `${resultado.content}\n${nota}` : nota;
    return resultado;
  }
  if (resultado.content === undefined) resultado.content = [{ type: "text", text: nota }];
  return resultado;
}

// En el hook posterior (execute.after) el resultado ya existe: ahí se
// adjunta lo que el hook previo dejó en `event.mapaContexto`.
export function aplicarMapaAResultado(event) {
  try {
    const nota = event?.mapaContexto;
    if (!nota || event.result === undefined) return;
    event.result = adjuntarTextoAResultado(event.result, nota);
    delete event.mapaContexto;
  } catch {}
}

function ejecutarRelayMapa(projectDir, args) {
  try {
    const ancla = fileURLToPath(new URL("../../bin/relay", import.meta.url));
    const cmd = relayCmdPara(ancla, ...args);
    const res = spawnSync(cmd[0], cmd.slice(1), {
      encoding: "utf8", timeout: 20000, cwd: projectDir, maxBuffer: 1024 * 1024,
    });
    return res.status === 0 ? String(res.stdout || "") : "";
  } catch { return ""; }
}

export function adjuntarMapa(event, projectDir, ejecutar = null) {
  try {
    if (!devWorktree(projectDir)) return;
    const clase = clasificarLectura(event);
    if (!clase) return;
    const correr = ejecutar || ((args) => ejecutarRelayMapa(projectDir, args));
    const argv = [
      "mapa", "racha", event.sessionID || "unknown",
      "--herramienta", clase.herramienta, "--objetivo", clase.objetivo,
    ];
    if (clase.simbolo) argv.push("--simbolo", clase.simbolo);
    const texto = String(correr(argv) || "").trim();
    if (!texto) return;
    event.mapaContexto = `mapa de lo que estás buscando: ${texto}`;
    if (event.result !== undefined) aplicarMapaAResultado(event);
  } catch { /* fail-open: un mapa nunca bloquea una lectura */ }
}

export function aplicarReglasCompartidas(root, event, projectDir = "", binario = "", adaptacion = {}) {
  const dir = projectDir || event?.input?.workdir || process.cwd();
  const herramienta = adaptacion.herramientaSubagente || "";
  const pidsLanzados = adaptacion.pidsLanzados;
  enforceSubagenteRol(root, event, herramienta);
  enforceQuestion(root, event, dir);
  enforceBoundedRead(root, event, dir);
  acotarLectura(event);
  adjuntarMapa(event, dir);
  if (event?.tool === "write" || event?.tool === "edit") {
    enforceEscrituraPrincipal(root, event, dir);
    enforceSesionRelevada(root, event, dir);
    enforceStatusSoloStatuspy(root, event);
    return;
  }
  if (event?.tool !== "shell" && event?.tool !== "bash") return;
  enforcePmSession(root, event, binario);
  enforceSkillInstalada(root, event);
  enforceSesionSoloPo(root, event, dir);
  enforceMensajeBuzon(root, event);
  enforceSesionRelevada(root, event, dir);
  enforcePublicarSoloDueno(root, event, dir);
  enforceAwayOwnerOnly(root, event);
  enforceMaquetaAprobarSoloDueno(root, event);
  enforceMergearSoloPo(root, event, dir);
  enforceHarnessDev(root, event, dir);
  enforceSuiteDev(root, event, dir);
  enforceFilteredTests(root, event, dir);
  enforceStatusSoloStatuspy(root, event);
  enforceUnboundedScan(root, event, dir);
  enforceServidor(root, event, dir);
  enforceSleep(root, event);
  enforceEsperaVacia(root, event);
  enforceSondeo(root, event);
  enforceGit(root, event, dir);
  enforceCopiaRepo(root, event);
  enforceLaunchctl(root, event);
  enforceKill(root, event, dir, pidsLanzados);
}

// Las entradas de hook por stdin viven en adapters/<familia>/hook.js: este
// módulo solo presta las reglas, sin saber qué harness las invoca.
