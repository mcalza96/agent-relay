import { appendFileSync, existsSync, readFileSync, statSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { devWorktree, sesionTokens } from "./gestion.js";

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

export function shellSegments(cmd) {
  const segments = [], words = [];
  let word = "", quote = null, started = false;
  const flush = () => { if (started) words.push(word); word = ""; started = false; };
  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i];
    if (c === "\\" && quote !== "'") {
      word += cmd[++i] || ""; started = true;
    } else if (quote) {
      if (c === quote) quote = null;
      else word += c;
    } else if (c === '"' || c === "'") {
      quote = c; started = true;
    } else if (/[;&|\n]/.test(c)) {
      flush(); segments.push(words.splice(0));
    } else if (/\s/.test(c)) flush();
    else { word += c; started = true; }
  }
  flush(); segments.push(words);
  return segments;
}

export function isDirectPmLaunch(cmd) {
  const isPm = title => /^(?:PO$|PM-)/i.test(title || "");
  for (const words of shellSegments(cmd.split("<<")[0])) {
    const cli = words.findIndex(word => basename(word) === "opencode");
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

export function enforcePmSession(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isDirectPmLaunch(command)) return;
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
    const i = words.findIndex(word => basename(word) === "inbox.py");
    return i >= 0 && ["send", "reply"].includes(words[i + 1]);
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
  throw new Error("bloqueado: mensaje-dolar. El shell reemplaza $0..$9 antes de que inbox.py vea el " +
    "mensaje («US$0,40» llegaba como «US/bin/zsh,40»). Pon el mensaje entre comillas simples " +
    "('US$0,40') o escapa el signo (\\$).");
}


// 2026-11-13: dos veces un PO cumplió «actualiza la skill» con reset --hard y mv sobre la copia
// instalada, y se llevó trabajo sin commit de otra sesión. Se actualiza solo avanzando.
const SKILL_INSTALADA = /skills\/scrum-kanban-agents(?![\w-])/;
const DESTRUCTIVO = /\bgit\b[^;&|\n]*\b(?:reset\s+--hard|checkout\s+(?:-f\b|--\s|\.(?:\s|$))|restore\b|clean\b|stash\b)|(?:^|[\s;&|(])(?:mv|rm)\s/;

export function isSkillInstaladaDestructiva(cmd, workdir = "") {
  if (!DESTRUCTIVO.test(cmd)) return false;
  return SKILL_INSTALADA.test(cmd) || SKILL_INSTALADA.test(workdir);
}

export function enforceSkillInstalada(root, event) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isSkillInstaladaDestructiva(command, event.input?.workdir || "")) return;
  logBloqueo(root, event.sessionID || "unknown", command, "skill-instalada");
  throw new Error("bloqueado: skill-instalada. La copia instalada de la skill se actualiza solo con " +
    "`git -C ~/.claude/skills/scrum-kanban-agents pull --ff-only`. Si falla por cambios locales, son " +
    "trabajo de otra sesión: no los borres, muevas ni resetees; avisa al dueño.");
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

export function enforcePublicarSoloDueno(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  if (!isPublicarBlocked(command)) return;
  const rol = rolPregunta(event.sessionID || "unknown", projectDir, root);
  // DIST-PUBLICAR-R3: «solo el dueño publica» incluye al PO con buzón
  // (rolPregunta no lo reconoce y lo usan otras reglas: no se toca).
  const esPO = (process.env.AGENT_RELAY_BUZON || "").trim() === "PO";
  if (rol.rol !== "dev" && rol.rol !== "pm" && !esPO) return;
  const nombre = rol.rol ?? "po";
  const detalle = rol.detalle ?? "AGENT_RELAY_BUZON";
  logBloqueo(root, event.sessionID || "unknown", command, "publicar-solo-dueno", detalle);
  const destino = nombre === "dev" ? "--to <tu PM> --from dev-<tu ticket>" : "--to PO --from <tu buzón>";
  throw new Error(`bloqueado: publicar-solo-dueno (${nombre}, ${detalle}). Solo el dueño ` +
    `publica releases en agent-relay-releases. Si hace falta un release, pide por buzón con ` +
    `\`relay inbox send ${root} ${destino} "[publicar] <motivo>"\` y sigue con otro encargo.`);
}
