import { appendFileSync, existsSync } from "node:fs";
import { basename, join } from "node:path";

export function logBloqueo(root, sessionID, cmd, regla, extra = "") {
  try {
    if (!existsSync(root)) return; // never create a mailbox folder
    const logPath = join(root, ".bloqueos.log");
    const fecha = new Date().toISOString();
    const recortado = cmd.replace(/\s+/g, " ").slice(0, 120).replace(/\n/g, " ");
    const linea = `${fecha} ${sessionID} "${recortado}" ${regla}${extra ? " " + extra : ""}\n`;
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
