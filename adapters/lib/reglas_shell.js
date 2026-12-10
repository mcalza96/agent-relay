// Reglas de shell compartidas (git, servidores, comandos largos, launchctl, subagentes).
// Sin nombres de harness: los enganches pasan su familia y su binario como datos.
import { execSync, execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, realpathSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "./gestion.js";
import { relayCmdPara } from "./relay.js";
import { interactiveEditorBlock, messagelessDetail } from "./git_editor.js";
import { esMergeDirectoPo, esSesionPo, logBloqueo, shellSegments } from "./shell_guard.js";

export function isLaunchctlBlocked(cmd) {
  const run = cmd.split("<<")[0]
    .replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
  return /(^|[;&|(]\s*|\bsudo\s+)launchctl\s+(bootout|unload|disable|remove|stop)\b/m.test(run);
}

export const SLEEP_UMBRAL = 5; // segundos, configurable por dueño

export function isSleepBlocked(cmd) {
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

// ESPERA-SIN-TURNOS: el turno vacío se rechaza para que el agente no sondee;
// lo que expande variables, redirige o consume otra cosa sigue pasando.
export function isEsperaVaciaBlocked(cmd) {
  const segs = shellSegments(cmd.split("<<")[0]).filter(s => s.length);
  if (!segs.length) return { blocked: false };
  if (!segs.every(segmentoVacio)) return { blocked: false };
  const cabezas = [...new Set(segs.map(s => basename(s[0])))].join("+");
  return { blocked: true, regla: "espera-vacia", detalle: cabezas };
}

const GIT_RULES = [
  [/^stash\b(?!\s+(list|show)\b)/, "git-stash"],
  [/^(checkout|switch|restore)\b/, "git-checkout"],
  [/^reset\b.*--(hard|merge|keep)\b/, "git-reset-hard"],
  [/^clean\b.*(?:\s-[a-zA-Z]*f|\s--force\b)/, "git-clean"],
  [/^add\b.*(\s-A\b|\s--all\b|\s\.(\s|$)|\s-u\b|\s--update\b)/, "git-add-todo"],
  [/^commit\b.*(\s-[a-zA-Z]*a[a-zA-Z]*\b|\s--all\b|\s--amend\b)/, "git-commit-todo"],
];

export const GIT_PLAZO_MS = 10000, vencido = e => e?.code === "ETIMEDOUT" || e?.signal === "SIGTERM";
export function gitPaths(dir) {
  return execFileSync("git", ["-C", dir, "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"],
    { encoding: "utf8", timeout: GIT_PLAZO_MS, stdio: ["ignore", "pipe", "ignore"] }).trim().split("\n");
}

export function sharedCheckout(projectDir, gestion = false) {
  let mains; // se calcula solo cuando una regla de git calza: el resto de los comandos no paga git
  const memo = new Map();
  const mainOf = (dir) => { try { return dirname(gitPaths(dir)[1]); } catch (e) { if (vencido(e)) throw e; return null; } };
  return (dir) => {
    try {
      mains ??= new Set([mainOf(projectDir), gestion ? mainOf(raizGestion(projectDir)) : null].filter(Boolean));
      if (!mains.size) return false;
      if (!memo.has(dir)) {
        let top = null;
        try { top = gitPaths(dir)[0]; } catch (e) { if (vencido(e)) throw e; }
        memo.set(dir, mains.has(top));
      }
      return memo.get(dir);
    } catch { return true; } // solo un git vencido llega aquí: falla cerrado, sin memo
  };
}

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
    citar("dev_worktree", "descartar", inbox, "--pedido", data.id, "--causa", "{rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa}");
  return { blocked: true, regla: "git-cierre-administrado", detalle: data.id,
    command: cerrar, alternativa };
}

const pushesMain = (args) => args.filter(word => !word.startsWith("-")).slice(1)
  .some(spec => ["main", "refs/heads/main"].includes(spec.replace(/^\+/, "").split(":").pop()));

// D3: `--forzar` instala main sin gate, igual que `gh pr merge`: solo la hace
// el dueño o claude (la sesión del PO), nunca otro agente.
const esSkillForzar = (words) => {
  const prog = (words[0] || "").split("/").pop();
  if (/^relay(\.pyz?)?$/.test(prog)) return words[1] === "skill_al_dia";
  if (/^python3?$/.test(prog) && /^relay(\.pyz?)?$/.test((words[1] || "").split("/").pop()))
    return words[2] === "skill_al_dia";
  return false;
};

// MERGE-DIRECTO-PO: el adapter decide si la sesión es el PO y trae el permiso
// como dato. La regla solo sabe que un `gh pr merge` con --match-head-commit
// puede pasar cuando ese dato dice que sí; el registro de roles vive en lib.
const mergeConMatch = palabras => {
  const args = palabras.slice();
  while (/^\w+=/.test(args[0] || "")) args.shift();
  const i = args.indexOf("--match-head-commit");
  if (i >= 0 && args[i + 1] && !args[i + 1].startsWith("-")) return true;
  return args.some(a => a.startsWith("--match-head-commit=") && a.length > "--match-head-commit=".length);
};

export const esSkillForzarCmd = cmd => shellSegments(cmd.split("<<")[0]).some(palabras => {
  const words = palabras.slice();
  while (/^\w+=/.test(words[0] || "")) words.shift();
  return esSkillForzar(words) && words.includes("--forzar");
});

// `sesionPo`: el adapter ya resolvió que la sesión es el PO (dato, no regla).
export function isGitBlocked(cmd, cwd, isShared, isApp = () => false, sesionPo = false, env = process.env) {
  let dir = cwd;
  for (const palabras of shellSegments(cmd.split("<<")[0])) {
    const words = palabras.slice();
    if (words[0] === "cd" && words[1]) {
      const target = words[1].replace(/^~(?=\/|$)/, process.env.HOME || "~");
      dir = target.startsWith("/") ? target : join(dir, target);
      continue;
    }
    while (/^\w+=/.test(words[0] || "")) words.shift();
    if (esSkillForzar(words) && words.includes("--forzar")) {
      if (!sesionPo)
        return { blocked: true, regla: "integrar-a-main", detalle: "relay skill_al_dia --forzar" };
      continue;
    }
    if (words[0] === "gh" && words[1] === "pr" && words[2] === "merge") {
      if (!sesionPo || !mergeConMatch(words.slice(3)))
        return { blocked: true, regla: "integrar-a-main", detalle: "gh pr merge" };
      continue;
    }
    if (words.shift() !== "git") continue;
    const sinEditor = messagelessDetail(words, env);
    if (sinEditor) return { blocked: true, regla: "git-interactive-editor", detalle: sinEditor };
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

const ROL_SUBAGENTE = /^\s*(pm|dev)\b/i;

const LENTO = /verificar-commit|scripts\/suite\.sh|dev_worktree\.py\s+(cerrar|integrar|reubicar|descartar|registrar-pr|mergear)\b|relay(\.py|\.pyz)?\s+dev_worktree\s+(cerrar|integrar|reubicar|descartar|registrar-pr|mergear)\b/;
const largas = binario => [
  LENTO,
    /^((\S*\/)?(npx|bunx)\s+|(pnpm|yarn)\s+(exec\s+|dlx\s+)?)?(\S*\/)?(vitest|jest|pytest|tsc|eslint|next\s+(build|typegen|dev))\b/,
  /^npx\s+--prefix\s+\S+\s+(\S*\/)?(vitest|jest|pytest|tsc|eslint|next\s+(build|typegen|dev))\b/,
  /^(npm|pnpm|yarn)\s+(run\s+)?(test|build|lint|typecheck|dev)\b|^(npx\s+)?(\S*\/)?tsx\b|^(npx\s+)?(\S*\/)?node\s+--test\b|^python3?\s+-m\s+(unittest|pytest)\b/,
  /^gh\s+(pr\s+checks|run\s+watch)\b|^git\s+(-[Cc]\s+\S+\s+|-\S+\s+)*push\b/,
  /^find\s+(~|\$HOME|(\/[^/\s]+){0,2})\/?(\s|$)/,
  /^bash\s+\S*scripts\/\S*\.sh\b/,
  /^curl\b.*(localhost|127\.0\.0\.1)/,
  /^node\s+-e\b[\s\S]*setTimeout/,
  /--headless[\s\S]*--screenshot|--screenshot[\s\S]*--headless/,
  /^python3?\s+(<<|-c\b|\S+\.py\b)/,
  binario ? new RegExp("^(\\S*/)?" + binario + "\\s+run\\b[\\s\\S]*--session\\b") : /$^/,
];
const SOLO_LEE = /^(grep|rg|echo|printf|cat|sed|awk|head|tail|less|wc|ls)$/;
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

const SKILL = canonicalPath(fileURLToPath(new URL("../../", import.meta.url)));

// ESTRUCTURA-ENTRADA-UNICA: `relay <modulo>` ya no se decide por la existencia
// de `scripts/<modulo>.py` (la raíz solo tiene relay.py). La tabla única de
// comandos sigue siendo core/layout.py: se lee una vez por proceso, sin copiar
// la lista al JS y sin subprocesos en el camino del guard.
let _tablaModulos;
function tablaModulos() {
  if (_tablaModulos === undefined) {
    _tablaModulos = new Map();
    try {
      const texto = readFileSync(join(SKILL, "scripts", "core", "layout.py"), "utf8");
      const bloque = texto.match(/MODULES[^=]*=\s*\{([\s\S]*?)\n\}/);
      if (bloque) {
        for (const m of bloque[1].matchAll(
            /^\s*"([^"]+)"\s*:\s*\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*\)/gm)) {
          _tablaModulos.set(m[1], m[3] === "__init__" ? m[2] : `${m[2]}/${m[3]}`);
        }
      }
    } catch {}
  }
  return _tablaModulos;
}
function modulosRelay() {
  return new Set([...tablaModulos().keys()].filter(k => !k.includes(".")));
}

function referenciaAyudante(base, familia) {
  for (const d of [join(SKILL, "scripts"), join(SKILL, "adapters", familia)]) {
    try {
      const p = join(d, base);
      if (existsSync(p)) return p;
    } catch {}
  }
  return null;
}
function esAyudante(segment, base = null, familia = "") {
  const [prog, first = "", second = ""] = segment.split(" ");
  let modulo = null;
  if (prog.split("/").pop() === "relay" && first && !first.startsWith("-")) modulo = first;
  else if (/^python3?$/.test(prog.split("/").pop()) && first.split("/").pop() === "relay.py" &&
    second && !second.startsWith("-")) modulo = second;
  if (modulo) {
    if (!modulosRelay().has(modulo)) return false;
    const progBase = prog.split("/").pop();
    if (!/^python3?$/.test(progBase)) return true;  // binario `relay`
    // Igual que con los `.py` sueltos: una copia ajena del relay cuenta como
    // ayudante SOLO si es byte-idéntica a la fuente versionada.
    let ruta = first.replace(/^(~|\$HOME)(?=\/)/, process.env.HOME || "~");
    if (!ruta.startsWith("/")) {
      if (!base) return false;
      ruta = join(base, ruta);
    }
    if (canonicalPath(dirname(ruta)) === join(SKILL, "scripts")) return true;
    try {
      return readFileSync(ruta, "utf8") === readFileSync(join(SKILL, "scripts", "relay.py"), "utf8");
    } catch { return false; }
  }
  const [python, script = ""] = [prog, first];
  if (!/^python3?$/.test(python.split("/").pop()) || !script.endsWith(".py")) return false;
  let ruta = script.replace(/^(~|\$HOME)(?=\/)/, process.env.HOME || "~");
  if (!ruta.startsWith("/")) {
    if (!base) return false;
    ruta = join(base, ruta);
  }
  const dir = canonicalPath(dirname(ruta));
  if ([join(SKILL, "scripts"), join(SKILL, "adapters", familia)].includes(dir)) return true;
  const nombre = ruta.split("/").pop();
  const destino = tablaModulos().get(nombre.slice(0, -3));
  const ref = destino ? join(SKILL, "scripts", destino + ".py")
                      : referenciaAyudante(nombre, familia);
  if (!ref) return false;
  try {
    return readFileSync(ruta, "utf8") === readFileSync(ref, "utf8");
  } catch {
    return false; // no existe o no se lee: copia desconocida, bloquea
  }
}

export function isLongCommand(cmd, base = null, familia = "", binario = "") {
  const largasRe = largas(binario);
  return commandsOf(cmd, base).some(({ segment, dir }) => {
    const abs = !dir ? base : dir.startsWith("/") ? dir : base ? join(base, dir) : null;
    return !SOLO_LEE.test(segment.split(" ")[0].split("/").pop()) &&
      !/(^|\s)--(help|version)\b/.test(segment) &&
      (LENTO.test(segment) || !esAyudante(segment, abs, familia) && largasRe.some(re => re.test(segment)));
  });
}

const SERVIDOR = /^(npx\s+|bunx\s+|(pnpm|yarn)\s+(exec\s+)?)?(\S*\/)?next\s+(dev|start)\b|^(npm|pnpm|yarn|bun)\s+(run\s+)?(dev|start)\b/;
export function serverDir(cmd, base) {
  const hit = commandsOf(cmd).find(({ segment }) => SERVIDOR.test(segment) && !/(^|\s)--(help|version)\b/.test(segment));
  if (!hit) return null;
  return resolve(base, (hit.dir || ".").replace(/^~(?=\/|$)/, process.env.HOME || "~"));
}

export const TOPE_SERVIDORES = 5;

export function nextServers() {
  const real = p => { try { return realpathSync(p); } catch { return p; } };
  const run = args => { const r = spawnSync(args[0], args.slice(1), { encoding: "utf8", timeout: GIT_PLAZO_MS });
    if (vencido(r.error) || r.signal === "SIGTERM") throw new Error(`bloqueado: ${args[0]} vencido; no se mide el tope de servidores. Reintenta.`);
    return r.stdout || ""; };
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

export function isSubagentRolBlocked(tool, input, herramienta = "") {
  // `subagent` es el alias genérico; el nombre propio de la herramienta llega
  // como dato del adapter (task en un harness, Agent en otro).
  if (tool !== "subagent" && !(herramienta && tool === herramienta)) return false;
  return ROL_SUBAGENTE.test((input && input.description) || "");
}

export function enforceGit(root, event, projectDir) {
  const command = event?.input?.command || "";
  const sessionID = event?.sessionID || "unknown";
  const esSharedGit = sharedCheckout(projectDir, true);
  const repoDe = dir => { try { return gitPaths(dir)[1]; } catch { return null; } };
  const repoProyecto = repoDe(projectDir);
  const esApp = dir => { const repo = repoDe(dir); return repo !== null && repo === repoProyecto; };
  const esPo = esSesionPo(root);
  const gitRes = isGitBlocked(command, projectDir, esSharedGit, esApp, esPo);
  if (esPo && !gitRes.blocked && esMergeDirectoPo(command))
    logBloqueo(root, sessionID, command, "merge-directo-po");
  if (esPo && !gitRes.blocked && esSkillForzarCmd(command))
    logBloqueo(root, sessionID, command, "skill-forzar-po");
  if (!gitRes.blocked) return;
  logBloqueo(root, sessionID, command, gitRes.regla, gitRes.detalle);
  if (gitRes.regla === "integrar-a-main") {
    const relayPy = fileURLToPath(new URL("../../scripts/relay.py", import.meta.url));
    const [rcmd, ...rargs] = relayCmdPara(projectDir, relayPy, "dev_worktree", "mergear", root, "--pr", "<N>");
    throw new Error(`bloqueado: ${gitRes.regla} (${gitRes.detalle}). A main de la aplicación se entra solo con ` +
      `\`${[rcmd, ...rargs].join(" ")}\`: ` +
      `un pedido o una línea con su PR registrado. Todo cambio pasa por un PM: pídele el pedido, ` +
      `él lo lanza, verifica y registra el PR antes del merge.`);
  }
  if (gitRes.regla === "git-interactive-editor")
    throw new Error(interactiveEditorBlock(gitRes.detalle));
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

// BUILD-COMPARTIDO (03-12): un agente clonó el repo en un tmp y compiló todo el
// workspace Rust desde cero con la máquina en load 53; el gate de merge quedó
// sin CPU. El árbol de trabajo es el worktree asignado: no se copia el repo.
const COPIA_REPO = /^(?:-[cC] \S+ )*(?:clone|worktree add)(?: |$)/;

export function isCopiaRepoBlocked(cmd) {
  return shellSegments(cmd.split("<<")[0]).some(palabras => {
    const i = palabras.findIndex(w => !/^\w+=/.test(w));  // salta VAR=valor
    return i >= 0 && basename(palabras[i]) === "git"
      && COPIA_REPO.test(palabras.slice(i + 1).join(" "));
  });
}

export function enforceCopiaRepo(root, event) {
  const command = event?.input?.command || "";
  if (!isCopiaRepoBlocked(command)) return;
  // El PO abre sus ramas de arreglo (merge directo urgente); el bloqueo es para devs y PMs.
  if (esSesionPo(root)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "copia-repo");
  throw new Error(
    "bloqueado: copia-repo. Cada copia del repositorio recompila todo desde cero y le quita CPU " +
    "al gate de los demás. Trabaja en tu worktree. Para leer otra versión usa " +
    "`git show <sha>:<ruta>` o `git diff <base>..HEAD`; los rojos de la base ya vienen en tu recibo " +
    "(`rojo_base`). Si de verdad necesitas otro árbol, pídeselo a tu PM."
  );
}

export function enforceLaunchctl(root, event) {
  const command = event?.input?.command || "";
  if (!isLaunchctlBlocked(command)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "launchctl-barrido");
  throw new Error(
    `bloqueado: launchctl-barrido. El barrido vigila que el trabajo avance, y más que nunca durante ` +
    `una pausa. Qué hacer: para pausar, escribe \`<PM dueño> <ticket>\` en la primera línea de ` +
    `inbox/.pausa; el barrido deja de empujar a los demás y de lanzar devs, y sigue vigilando al ` +
    `dueño. Si de verdad hay que bajar un servicio, lo hace el dueño a mano.`
  );
}

export function enforceSleep(root, event) {
  const command = event?.input?.command || "";
  const sleepRes = isSleepBlocked(command);
  if (!sleepRes.blocked) return;
  if (sleepRes.regla === "sleep-loop")
    logBloqueo(root, event.sessionID || "unknown", command, "sleep-loop", sleepRes.detalle);
  else
    logBloqueo(root, event.sessionID || "unknown", command, "sleep-umbral", sleepRes.detalle);
  throw new Error(
    `bloqueado: ${sleepRes.regla} (${sleepRes.detalle}). No se permite sleep en loop (while/until/for con ` +
    `sleep) ni sleep N con N>${SLEEP_UMBRAL} (umbral ${SLEEP_UMBRAL}s configurable). Alternativa: corre ` +
    `el comando en segundo plano y sigue con otra cosa o termina el turno: el runtime te despierta ` +
    `con la salida al terminar, no la sondees; o usa \`bash scripts/suite.sh --resultado\` si ya ` +
    `existe. Motivo: sleep en loop bloquea el turno y desperdicia 1,7 h-agente.`
  );
}

export function enforceEsperaVacia(root, event) {
  const command = event?.input?.command || "";
  const res = isEsperaVaciaBlocked(command);
  if (!res.blocked) return;
  // literal, no res.regla: el candado SYNC-REGLAS solo permite reglas dinámicas en sleep/git.
  logBloqueo(root, event.sessionID || "unknown", command, "espera-vacia", res.detalle);
  throw new Error(
    `bloqueado: ${res.regla} (${res.detalle}). No llenes la espera con turnos vacíos: termina tu ` +
    `turno: el runtime te entrega la salida del comando en segundo plano cuando termine. El aviso ` +
    `llega solo en un turno nuevo, no lo sondees.`
  );
}

export function enforceServidor(root, event, projectDir) {
  const command = event?.input?.command || "";
  const sessionID = event?.sessionID || "unknown";
  const dir = serverDir(command, event?.input?.workdir || projectDir);
  const todos = dir ? nextServers() : [];
  const vivos = dir ? serversIn(dir, todos) : [];
  if (vivos.length) {
    const lista = vivos.map(v => `puerto ${v.port} (pid ${v.pid})`).join(", ");
    logBloqueo(root, sessionID, command, "servidor-duplicado", lista);
    throw new Error(`bloqueado: servidor-duplicado. Ya hay un servidor en ${dir}: ${lista}. ` +
      "Úsalo: next dev recarga solo con tus cambios. Un worktree tiene un solo localhost; el PM muestra " +
      "lo integrado en el de su línea.");
  }
  if (todos.length >= TOPE_SERVIDORES) {
    const lista = todos.map(v => `puerto ${v.port} pid ${v.pid} en ${v.cwd}`).join("; ");
    logBloqueo(root, sessionID, command, "tope-servidores", lista);
    // PREVIEW-FUERA: there is no preview command any more; a spare server is the PO's call.
    throw new Error(`bloqueado: tope-servidores. Ya hay ${todos.length} servidores next en la máquina ` +
      `(tope ${TOPE_SERVIDORES}): ${lista}. Reutiliza uno de tu worktree o pide al PO que baje uno que ` +
      `ya no se use, con el pid y el motivo.`);
  }
}

function parseKillPids(cmd) {
  const pids = [];
  if (/\bkill\s+.*-0\b/.test(cmd)) return { pids: [], isCheck: true };
  const kills = cmd.split(/\bkill\b/);
  for (let i = 1; i < kills.length; i++) {
    let seg = kills[i].split(/[;\n&|]/)[0];
    if (/-\s*0\b/.test(seg)) continue;
    seg = seg.replace(/^\s*-\d+\s+/, " ");
    const nums = seg.match(/\b\d+\b/g);
    if (nums) nums.forEach(n => pids.push(n));
  }
  return { pids, isCheck: false };
}

function getPsTree() {
  try {
    const out = execSync("ps -A -o pid,ppid,command 2>/dev/null || ps -o pid,ppid,command -x 2>/dev/null || ps -o pid,ppid,command 2>/dev/null", { encoding: "utf8", timeout: GIT_PLAZO_MS });
    const map = new Map();
    for (const line of out.split("\n")) {
      const m = line.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/);
      if (m) map.set(m[1], { ppid: m[2], cmd: m[3] });
    }
    return map;
  } catch (e) { throw new Error(`bloqueado: sin-arbol-procesos no se verifica el kill (${vencido(e) ? "ps vencido" : e.message}). Reintenta.`); }
}

const isProtectedCommand = cmd => /verificar-commit|tsx --test|next dev/.test(cmd);

function isDescendantDouble(pid, launchedSet, tree1, tree2) {
  if (!tree1.has(pid) || !tree2.has(pid)) return false;
  if (launchedSet && launchedSet.has(pid)) return true;
  let cur = pid;
  const seen = new Set();
  while (cur && !seen.has(cur)) {
    seen.add(cur);
    const node = tree1.get(cur);
    if (!node) break;
    if (launchedSet && launchedSet.has(cur)) return true;
    cur = node.ppid;
    if (cur === "1" || cur === "0") break;
  }
  return false;
}

export function enforceKill(root, event, projectDir, pidsLanzados) {
  const command = event?.input?.command || "";
  const sessionID = event?.sessionID || "unknown";
  const effectiveCmd = command.split("<<")[0];
  const strippedKill = effectiveCmd.replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
  if (!/\b(kill|pkill|killall)\b/.test(strippedKill)) return;

  if (/\b(pkill|killall)\b/.test(strippedKill)) {
    logBloqueo(root, sessionID, command, "pkill-bloqueado");
    throw new Error(
      `bloqueado: pkill-bloqueado. No se puede saber de quién es el proceso. ` +
      `Motivo: proteger verificar-commit.sh, sus tsx --test y los servidores next dev ajenos. El candado huérfano se recupera solo. ` +
      `Qué hacer: espera el turno de la cola (verificar-commit se encola) o avisa al PM. ` +
      `Alternativa para tu propio proceso: usa kill con PID descendiente de tu sesión.`
    );
  }
  if (/\bkill\b[^;]*-0\b/.test(strippedKill)) return; // kill -0 es solo chequeo

  const { pids, isCheck } = parseKillPids(strippedKill);
  if (isCheck) return;
  if (pids.length === 0) {
    if (/\bkill\s+[%$]/.test(strippedKill) || /\bkill\s+-[0-9]+\s+[%$]/.test(strippedKill)) return;
    if (/lsof/i.test(strippedKill) && /xargs\s+kill/.test(strippedKill)) {
      logBloqueo(root, sessionID, command, "kill-lsof-bloqueado");
      throw new Error(
        `bloqueado: kill-lsof-bloqueado. Sin PID explícito no se puede verificar descendencia. ` +
        `Qué hacer: espera el turno de la cola o avisa al PM. Si es tu propio next dev, usa kill con PID que hayas lanzado (echo $!).`
      );
    }
    return;
  }

  const launchedSet = pidsLanzados?.get(sessionID) || new Set();
  const tree1 = getPsTree();
  let tree2 = tree1;
  try {
    execSync("ps -o pid -p 1 >/dev/null 2>&1", { timeout: 50 });
    tree2 = getPsTree();
  } catch {}

  for (const pid of pids) {
    const node = tree1.get(pid) || tree2.get(pid);
    const targetCmd = node ? node.cmd : "";
    if (isProtectedCommand(targetCmd) || isProtectedCommand(strippedKill)) {
      logBloqueo(root, sessionID, command, "kill-protegido", `pid ${pid} ${targetCmd.slice(0, 40)}`);
      throw new Error(
        `bloqueado: kill-protegido (pid ${pid}). verificar-commit.sh, tsx --test o next dev ajeno nunca ` +
        `se tocan; el candado huérfano se recupera solo. Qué hacer: espera el turno de la cola o avisa ` +
        `al PM. Si es un servidor next que sobra, pide al PO que lo baje, con el pid y el motivo.`
      );
    }
    if (!isDescendantDouble(pid, launchedSet, tree1, tree2)) {
      if (!tree1.has(pid) && !tree2.has(pid)) continue; // ya terminó: no hay proceso que matar
      logBloqueo(root, sessionID, command, "kill-ajeno", `pid ${pid}`);
      throw new Error(
        `bloqueado: kill-ajeno. kill sobre PID no descendiente de la sesión (pid ${pid}). Solo se ` +
        `permite kill sobre PIDs que descienden de procesos lanzados por tu misma sesión. ` +
        `Motivo: una sesión mató la verificación de otra. ` +
        `Qué hacer: espera el turno de la cola o avisa al PM.`
      );
    }
  }
}

export function enforceEscrituraPrincipal(root, event, projectDir) {
  const path = event?.input?.path || event?.input?.filePath;
  if (!path) return;
  let parent = dirname(resolve(projectDir, path));
  while (parent && !existsSync(parent) && parent !== dirname(parent)) parent = dirname(parent);
  const esCompartido = sharedCheckout(projectDir);
  if (esCompartido(projectDir) || !esCompartido(parent)) return;
  logBloqueo(root, event.sessionID || "unknown", path, "escritura-principal");
  throw new Error("bloqueado: escritura-principal. Este dev trabaja en su worktree; usa la ruta de su encargo.");
}

export function enforceSubagenteRol(root, event, herramienta = "") {
  if (!isSubagentRolBlocked(event?.tool, event?.input, herramienta)) return;
  logBloqueo(root, event.sessionID || "unknown", event.input.description, "subagente-rol");
  throw new Error("bloqueado: subagente-rol. Un PM es una sesión principal con buzón: " +
    "`relay inbox send <inbox> --to PM-x --from <tú> \"<encargo>\"`. Un dev se lanza con " +
    "`relay inbox lanzar <inbox> --pm PM-x --ticket <id> --prompt <ruta> --repo <app>`. " +
    "Los subagentes son solo para análisis auxiliar.");
}

