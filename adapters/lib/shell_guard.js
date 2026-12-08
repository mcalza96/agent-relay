import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { devWorktree, raizGestion, sesionTokens } from "./gestion.js";
import { relayCmdPara } from "./relay.js";
import { enforceCopiaRepo, enforceEscrituraPrincipal, enforceEsperaVacia, enforceGit, enforceKill,
  enforceLaunchctl, enforceServidor, enforceSleep, enforceSubagenteRol,
} from "./reglas_shell.js";
import { enforceHarnessDev } from "./regla_harness_dev.js";

// Formato de `.bloqueos.log`: `fecha sid "cmd" regla [extra]`.
// El lector es `scripts/firmas.py::_linea_bloqueo` (`"([^"]*)"`): no entiende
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
    "Usa wake.py --pm <inbox> <buzón> para comprobar su ID y registrar el alta o relevo.");
}


// 2026-11-18: «US$0,40» llegó al buzón como «US/bin/zsh,40». El shell expande $0..$9 dentro de
// comillas dobles antes de que inbox.py vea el texto, y $1..$9 vacíos desaparecen sin rastro: solo
// aquí, con el comando aún sin expandir, se puede frenar. Lo que va tras «<<» es un heredoc: fuera.
export function isMensajeConDolarExpandido(cmd) {
  const linea = cmd.split("<<")[0];
  if (!shellSegments(linea).some(words => {
    const i = words.findIndex(word => {
      const base = basename(word);
      return base === "inbox.py" || base === "relay.py" || base === "relay";
    });
    if (i < 0) return false;
    const base = basename(words[i]);
    if (base === "inbox.py") return ["send", "reply"].includes(words[i + 1]);
    // ESTRUCTURA-ENTRADA-UNICA: `relay[.py] inbox send|reply` manda lo mismo
    // que el antiguo `inbox.py send|reply`; el guard aplica la misma regla.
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
const SKILL_INSTALADA = /skills\/scrum-kanban-agents(?![\w-])/;
const DESTRUCTIVO = /\bgit\b[^;&|\n]*\b(?:reset\s+--hard|checkout\s+(?:-f\b|--\s|\.(?:\s|$))|restore\b|clean\b|stash\b)|(?:^|[\s;&|(])(?:mv|rm)\s/;

// GUARD-SKILL-SEGMENTO (2026-11-24): la regla se evalúa por segmento. Antes se
// bloqueaba si el comando ENTERO traía un destructivo en cualquier segmento y la
// ruta de la skill en cualquier otro (falso positivo M-1161: `rm -rf inbox` del
// dev encadenado con `dev_worktree.py entregar` de la skill). Ahora bloquea solo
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

export function isSkillInstaladaDestructiva(cmd, workdir = "") {
  return segmentoSkillDisparado(cmd, workdir) !== null;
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
// el único escritor del tablero es `scripts/status.py`. La red real que recupera
// lo que se pierde es GESTION-COMMITEADA; aquí solo se frena la escritura directa
// a `epic-*/STATUS.md` con Edit, Write o un shell que redirija / abra para
// escribir / haga `sed -i`. La regla vive UNA vez, junto a DESTRUCTIVO: el guard
// de opencode y el hook PreToolUse de claude la llaman con el mismo evento.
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

// Devuelve el fragmento que disparó, o null. `status.py` es la única excepción:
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
    const rutas = palabras.map(w => String(w).replace(/\\/g, "/"));
    const esTablero = bases.includes("status.py")
      || rutas.some(w => /(?:^|\/)board\/status\.py$/.test(w))
      || (bases.includes("relay.py") && palabras.includes("status"));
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
    "`pending`/`in progress`/`reported`/`closed` se derivan de los recibos; a mano solo " +
    "`status.py marcar <raíz> <ticket> deferred|dropped|returned`. Un dev no edita el tablero. " +
    "La red para recuperar lo que se pierda es GESTION-COMMITEADA.");
}


// 2026-11-13: el dev de SIM-289 firmó una cookie de sesión del dueño con el secreto de auth y
// sacó capturas contra producción; otros cinco scripts captura-*.ts hacían lo mismo. Un dev no
// verifica con login: se lo pasa al PO, que levanta un localhost para el dueño. Se mira el
// comando y cada archivo que nombra, porque `npx tsx scripts/captura.ts` no dice la cookie.
// SIN-QUESTION (2026-11-20, devolución F1): ningún dev ni PM pregunta al humano con `question`;
// preguntan por buzón. La identidad no depende del registro de PM
// (candado `test_no_hay_interruptor`: el guard nunca lo lee):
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
    "que mirar con sesión: tu PM se lo pasa al PO, que levanta un localhost para el dueño.");
}

// SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no puede seguir
// actuando. Si la sesión no es la registrada para su buzón, se bloquea lo que
// muta estado; la lectura sigue permitida para que explique qué pasó. La
// identidad y el registro viven en Python (`inbox.py relevada`: registro +
// AGENT_RELAY_BUZON + título + lecturas); aquí solo el clasificador de
// comandos. El guard nunca lee el registro de PM (candado
// `test_no_hay_interruptor`).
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
    if (prog === "relay" || prog === "relay.py") {
      [modulo, sub] = pos;
    } else if (/^python\d?$/.test(prog)) {
      const script = pos[0];
      if (!script || !script.endsWith(".py")) continue;
      const tras = pos.slice(1);
      const base = script.split("/").pop();
      if (base === "inbox.py") [modulo, sub] = ["inbox", tras[0]];
      else if (base === "dev_worktree.py") [modulo, sub] = ["dev_worktree", tras[0]];
      else if (base === "relay.py") [modulo, sub] = tras;
      else continue;
    } else if (prog === "inbox.py") {
      [modulo, sub] = ["inbox", pos[0]];
    } else if (prog === "dev_worktree.py") {
      [modulo, sub] = ["dev_worktree", pos[0]];
    } else continue;
    // T-SESION: registrar da de alta la sesión en su harness (último
    // registro gana): una sesión vieja no puede re-registrarse.
    if (modulo === "inbox" && ["send", "ack", "lanzar", "registrar"].includes(sub)) return true;
    // T-SESION: dev_worktree muta (la lectura --help sale por el carve-out de arriba).
    if (modulo === "dev_worktree" && sub) return true;
  }
  return false;
}

// T-SESION (2026-11-21): wake.py --pm con --adoptar/--repo da de alta o
// reemplaza la sesión en el registro (pm_sessions.configure): una sesión
// vieja no puede re-registrarse (E5: gana el último registro). Sin esos
// flags solo lista estado y pasa, como inbox read. --reemplazar solo no
// muta: sin --adoptar/--repo el parser lo rechaza antes de tocar nada.
function esWakePmMutante(args) {
  const prog = args[0].split("/").pop();
  let i = 1;
  if (prog === "relay" || prog === "relay.py") {
    if (args[1] !== "wake") return false;
    i = 2;
  } else if (/^python\d?$/.test(prog)) {
    const j = args.findIndex((w, k) => k >= 1 && !w.startsWith("-") && w.endsWith(".py"));
    if (j < 0) return false;
    const base = args[j].split("/").pop();
    if (base === "wake.py") i = j + 1;
    else if (base === "relay.py" && args[j + 1] === "wake") i = j + 2;
    else return false;
  } else if (prog !== "wake.py") return false;
  const flags = args.slice(i).filter(w => w.startsWith("--")).map(w => w.split("=")[0]);
  return flags.includes("--pm") && (flags.includes("--adoptar") || flags.includes("--repo"));
}

// DIST-PUBLICAR-R2: solo el dueño publica releases en agent-relay-releases
// (antes solo estaba en el docstring de publicar.py). Dev y PM no crean
// releases: ni por `relay publicar` / `publicar.py` ni directo con
// `gh release create` (la misma acción por fuera del script). `gh release
// view` (lectura) y mencionarlo (echo) pasan.
export function isPublicarBlocked(cmd) {
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const args = [...words];
    while (/^\w+=/.test(args[0] || "")) args.shift();
    if (!args.length) continue;
    const prog = basename(args[0]);
    if (prog === "relay" && args[1] === "publicar") return true;
    if (prog === "relay.py" && args[1] === "publicar") return true;
    if (prog === "publicar.py") return true;
    if ((prog === "python3" || prog === "python") && args[1]) {
      const script = basename(args[1]);
      if (script === "publicar.py") return true;
      if (script === "relay.py" && args[2] === "publicar") return true;
    }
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

// SESION-RELEVADA: the query (`inbox relevada`: registry + title +
// reads) folds the harness transcript on every call (measured: a 357k-line /
// 1.3 GB transcript takes ~23 s cold; every hook is a fresh node process and
// every query a fresh python process, with no memory between them; the old
// 10 s timeout died on every mutating command: 596/596 `sesion-relevada`
// lines in the real log were `error-plugin` + fail-open). Single chokepoint
// for both calls (enforce + question): returns the output, or null on failure.
//
// R2: per-session on-disk cache. A hit needs the same env mailbox (claim
// source) and an unchanged session transcript (no new reads); anything else
// means a fresh query. No cache without a transcript (the sqlite harness
// answers in ms, nothing to skip) and never on failure (fail-open stays
// live). Registry succession is covered without the guard ever reading the
// registry itself (see test_no_hay_interruptor): any registration-class
// command observed here drops the whole cache first (see
// esComandoRegistraSesion), so the next query re-reads the registry in
// Python. Registry edits made outside any guard (owner surgery by hand)
// are not observed; they self-heal on the next transcript change.
const RELEVADA_TIMEOUT_MS = 120000;
const RELEVADA_CACHE_DIR = "agent-relay-relevada";
const RELEVADA_CACHE_VERSION = 2;

function fileSignature(path) {
  try {
    const st = statSync(path);
    return `${st.ino}:${st.size}:${st.mtimeMs}`;
  } catch {
    return null;
  }
}

// The session transcript in the layout the harness reads
// (`$CLAUDE_PROJECTS_DIR/*/<sid>.jsonl`); null when there is none.
function sessionTranscript(sessionID) {
  if (!/^[\w.-]+$/.test(sessionID || "")) return null;
  try {
    const base = process.env.CLAUDE_PROJECTS_DIR || join(homedir(), ".claude", "projects");
    for (const dir of readdirSync(base)) {
      const candidate = join(base, dir, sessionID + ".jsonl");
      if (existsSync(candidate)) return candidate;
    }
  } catch {}
  return null;
}

// Everything the cached answer depends on that the guard may see: the env
// mailbox (claim source) and the transcript tail (new reads). Registry
// succession is handled by dropping the cache when a registration-class
// command is observed (see esComandoRegistraSesion), never by reading it.
function relevadaContext(sessionID) {
  const transcript = sessionTranscript(sessionID);
  if (!transcript) return null;
  const transcriptSig = fileSignature(transcript);
  if (!transcriptSig) return null;
  return { transcriptSig, buzon: (process.env.AGENT_RELAY_BUZON || "").trim() };
}

function relevadaCachePath(root, sessionID) {
  const key = Buffer.from(`${root}\0${sessionID}`, "utf8").toString("base64url");
  return join(tmpdir(), RELEVADA_CACHE_DIR, key + ".json");
}

function relevadaSalida(root, sessionID) {
  const ctx = relevadaContext(sessionID);
  const cachePath = ctx ? relevadaCachePath(root, sessionID) : null;
  if (cachePath) {
    try {
      const cached = JSON.parse(readFileSync(cachePath, "utf8"));
      if (cached && cached.v === RELEVADA_CACHE_VERSION && cached.buzon === ctx.buzon &&
          cached.transcriptSig === ctx.transcriptSig &&
          typeof cached.salida === "string") return cached.salida;
    } catch {}
  }
  let salida;
  try {
    const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
    salida = execFileSync("python3", [relayPy, "inbox", "relevada", root, "--sesion", sessionID],
      { encoding: "utf8", timeout: RELEVADA_TIMEOUT_MS, stdio: ["ignore", "pipe", "pipe"] }).trim();
  } catch {
    return null;
  }
  if (!salida) return null;
  if (cachePath) {
    try {
      mkdirSync(join(tmpdir(), RELEVADA_CACHE_DIR), { recursive: true });
      const tmp = join(tmpdir(), RELEVADA_CACHE_DIR, `.${process.pid}.tmp`);
      writeFileSync(tmp, JSON.stringify({ v: RELEVADA_CACHE_VERSION, buzon: ctx.buzon,
        transcriptSig: ctx.transcriptSig, salida }), { mode: 0o600 });
      renameSync(tmp, cachePath);
    } catch {}
  }
  return salida;
}

// Registration-class commands (a new session taking over a mailbox) can
// replace the session on record, which the cache never reads itself. Any
// such command observed here drops the whole cache first, so the query
// below (and every later one) re-reads the registry in Python. Rare and
// fail-safe: at worst a needless re-fold, never a stale answer.
function relevadaInvalidar() {
  try {
    rmSync(join(tmpdir(), RELEVADA_CACHE_DIR), { recursive: true, force: true });
  } catch {}
}

export function esComandoRegistraSesion(cmd) {
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const args = [...words];
    while (args.length && /^\w+=/.test(args[0])) args.shift();
    if (!args.length) continue;
    if (/(^|\s)--(help|version)\b/.test(args.join(" "))) continue;
    // wake --pm that registers is evaluated with its flags, like above.
    if (esWakePmMutante(args)) return true;
    const prog = args[0].split("/").pop();
    const resto = args.slice(1);
    const pos = resto.filter(w => !w.startsWith("-"));
    let modulo = null, sub = null;
    if (prog === "relay" || prog === "relay.py") {
      [modulo, sub] = pos;
    } else if (/^python\d?$/.test(prog)) {
      const script = pos[0];
      if (!script || !script.endsWith(".py")) continue;
      const tras = pos.slice(1);
      const base = script.split("/").pop();
      if (base === "inbox.py") [modulo, sub] = ["inbox", tras[0]];
      else if (base === "relay.py") [modulo, sub] = tras;
      else continue;
    } else if (prog === "inbox.py") {
      [modulo, sub] = ["inbox", pos[0]];
    } else continue;
    if (modulo === "inbox" && sub === "registrar") return true;
  }
  return false;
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
  const salida = relevadaSalida(root, sessionID);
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

// PO-TECNICO: punto único de edición del buzón del rol (core/roles.py).
// Se resuelve una vez por proceso y se cachea; si no se puede resolver se
// devuelve null y esPO es falso (el guard nunca bloquea por una duda).
// ESTRUCTURA-ENTRADA-UNICA: la raíz ya no tiene `roles.py`; se importa la
// fuente real por su nombre canónico, sin depender de un archivo retirado.
let _poBuzon;
function poBuzon(root) {
  if (_poBuzon !== undefined) return _poBuzon;
  _poBuzon = null;
  try {
    const scripts = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "scripts");
    const codigo = "import sys; sys.path.insert(0, " + JSON.stringify(scripts) +
      "); from core import roles; print(roles.po(sys.argv[1]))";
    const salida = execFileSync("python3", ["-c", codigo, root || ""],
      { encoding: "utf8", timeout: 20000 }).trim();
    if (salida) _poBuzon = salida;
  } catch {}
  return _poBuzon;
}

// MERGE-URGENTE-NOCHE: la ventana `away` la abre solo el dueño, desde su
// terminal (o con `!`, que no pasa por el guard): ninguna sesión de agente,
// PO incluido, se da autonomía a sí misma.
export function isAwayOn(cmd) {
  return shellSegments(cmd.split("<<")[0]).some(palabras => {
    const args = [...palabras];
    while (/^\w+=/.test(args[0] || "")) args.shift();
    const i = /^python3?$/.test(basename(args[0] || "")) ? 1 : 0;
    return /^relay(\.pyz?)?$/.test(basename(args[i] || "")) && args[i + 1] === "away" && args[i + 2] === "on";
  });
}

export function enforceAwayOwnerOnly(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isAwayOn(command)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "away-owner-only");
  throw new Error("bloqueado: away-owner-only. Only the owner opens the away window, " +
    "from his own terminal: `relay away on <inbox> --until HH:MM`.");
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
  const destino = nombre === "dev" ? "--to <tu PM> --from dev-<tu ticket>" : "--to PO --from <tu buzón>";
  throw new Error(`bloqueado: publicar-solo-dueno (${nombre}, ${detalle}). Solo el dueño ` +
    `publica releases en agent-relay-releases. Si hace falta un release, pide por buzón con ` +
    `\`relay inbox send ${root} ${destino} "[publicar] <motivo>"\` y sigue con otro encargo.`);
}

export function isMergearCommand(cmd) {
  return shellSegments(cmd.split("<<")[0]).some(words => {
    const args = [...words];
    while (args.length && /^(?:\w+=|env$|command$|exec$|sudo$|nohup$)/.test(args[0])) args.shift();
    const i = args.findIndex(word => basename(word) === "dev_worktree.py");
    if (i >= 0) return args[i + 1] === "mergear";
    const relay = args.findIndex(word => basename(word) === "relay");
    return relay >= 0 && args[relay + 1] === "dev_worktree" && args[relay + 2] === "mergear";
  });
}

export function enforceMergearSoloPo(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isMergearCommand(command)) return;
  const rol = rolPregunta(event.sessionID || "unknown", projectDir, root);
  if (rol.rol !== "dev" && rol.rol !== "pm") return;
  logBloqueo(root, event.sessionID || "unknown", command, "mergear-solo-po", rol.detalle);
  throw new Error(`bloqueado: mergear-solo-po (${rol.rol}, ${rol.detalle}). Solo PO/dueño ejecuta mergear.`);
}

// Reglas de shell movidas desde el guard: se llaman solo desde el despachante.

function sesionPmReclamado(root, sessionID) {
  const salida = relevadaSalida(root, sessionID);
  if (salida === null) return null;
  const m = salida.match(/^(relevada|vigente)\s+(PM-[\w.-]+)/);
  return m ? { estado: m[1], buzon: m[2] } : null;
}

export function esMergeDirectoPo(cmd) {
  for (const palabras of shellSegments(cmd.split("<<")[0])) {
    const args = palabras.slice();
    while (/^\w+=/.test(args[0] || "")) args.shift();
    if (args[0] !== "gh" || args[1] !== "pr" || args[2] !== "merge") continue;
    const i = args.indexOf("--match-head-commit");
    if ((i >= 0 && args[i + 1] && !args[i + 1].startsWith("-")) ||
        args.some(a => a.startsWith("--match-head-commit=") && a.length > "--match-head-commit=".length))
      return true;
  }
  return false;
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
    if (pm) rol = { rol: "pm", detalle: `${pm.estado}:${pm.buzon}` };
  }
  if (rol.rol !== "dev" && rol.rol !== "pm") return;
  logBloqueo(root, event.sessionID || "unknown", "question", "question", rol.detalle);
  const destino = rol.rol === "dev" ? "--to <tu PM> --from dev-<tu ticket>" : "--to PO --from <tu buzón>";
  const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
  const [rcmd, ...rargs] = relayCmdPara(projectDir, relayPy,
    "inbox", "send", root, ...destino.split(" "), '"[bloqueo] <tu pregunta>"');
  throw new Error(`bloqueado: question (${rol.rol}, ${rol.detalle}). Ningún dev ni PM ` +
    `pregunta al humano: pregunta por buzón con \`${[rcmd, ...rargs].join(" ")}\` y termina ` +
    `el turno; te responden por buzón y el wake te despierta. Si solo esperabas un comando ` +
    `largo, no preguntes: ya corre en segundo plano (background: true) y el runtime te avisa al terminar, ` +
    `no lo sondees.`);
}

// GUARD-PUERTO: despachante único. No define reglas ni copia texto: delega en
// los `enforce*` en el mismo orden para todos los harness. El nombre no empieza
// con `enforce` a propósito (`test_sync_reglas.py` exige regla literal propia).
export function aplicarReglasCompartidas(root, event, projectDir = "", binario = "", adaptacion = {}) {
  const dir = projectDir || event?.input?.workdir || process.cwd();
  const herramienta = adaptacion.herramientaSubagente || "";
  const pidsLanzados = adaptacion.pidsLanzados;
  enforceSubagenteRol(root, event, herramienta);
  enforceQuestion(root, event, dir);
  if (event?.tool === "write" || event?.tool === "edit") {
    enforceEscrituraPrincipal(root, event, dir);
    enforceSesionRelevada(root, event, dir);
    enforceStatusSoloStatuspy(root, event);
    return;
  }
  if (event?.tool !== "shell" && event?.tool !== "bash") return;
  const command = event.input?.command || "";
  enforcePmSession(root, event, binario);
  enforceSkillInstalada(root, event);
  enforceSesionSoloPo(root, event, dir);
  enforceMensajeBuzon(root, event);
  enforceSesionRelevada(root, event, dir);
  // An allowed registration-class command takes effect right after this
  // hook passes: drop the cache so the next query re-reads the registry in
  // Python. A blocked attempt throws above and changes nothing, so nothing
  // is dropped for it.
  if (esComandoRegistraSesion(command)) relevadaInvalidar();
  enforcePublicarSoloDueno(root, event, dir);
  enforceAwayOwnerOnly(root, event);
  enforceMergearSoloPo(root, event, dir);
  enforceHarnessDev(root, event, dir);
  enforceStatusSoloStatuspy(root, event);
  enforceServidor(root, event, dir);
  enforceSleep(root, event);
  enforceEsperaVacia(root, event);
  enforceGit(root, event, dir);
  enforceCopiaRepo(root, event);
  enforceLaunchctl(root, event);
  enforceKill(root, event, dir, pidsLanzados);
}

// Las entradas de hook por stdin viven en adapters/<familia>/hook.js: este
// módulo solo presta las reglas, sin saber qué harness las invoca.
