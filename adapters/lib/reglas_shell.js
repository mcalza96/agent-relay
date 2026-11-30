// Reglas de shell compartidas (git, servidores, comandos largos, launchctl, subagentes).
// Sin nombres de harness: los enganches pasan su familia y su binario como datos.
import { execSync, execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, realpathSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { raizGestion } from "./gestion.js";
import { relayCmdPara } from "./relay.js";
import { shellSegments } from "./shell_guard.js";

export function isLaunchctlBlocked(cmd) {
  const run = cmd.split("<<")[0]
    .replace(/"[^"\\]*(?:\\.[^"\\]*)*"/g, '""').replace(/'[^'\\]*(?:\\.[^'\\]*)*'/g, "''");
  return /(^|[;&|(]\s*|\bsudo\s+)launchctl\s+(bootout|unload|disable|remove|stop)\b/m.test(run);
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
    citar("dev_worktree", "descartar", inbox, "--pedido", data.id, "--motivo", "<texto>");
  return { blocked: true, regla: "git-cierre-administrado", detalle: data.id,
    command: cerrar, alternativa };
}

const pushesMain = (args) => args.filter(word => !word.startsWith("-")).slice(1)
  .some(spec => ["main", "refs/heads/main"].includes(spec.replace(/^\+/, "").split(":").pop()));

// D3: `--forzar` instala main sin gate, igual que `gh pr merge`: solo la hace
// el dueño o claude, nunca un agente.
const esSkillForzar = (words) => {
  const prog = (words[0] || "").split("/").pop();
  if (/^relay(\.pyz?)?$/.test(prog)) return words[1] === "skill_al_dia";
  if (/^python3?$/.test(prog) && /^relay(\.pyz?)?$/.test((words[1] || "").split("/").pop()))
    return words[2] === "skill_al_dia";
  return false;
};

export function isGitBlocked(cmd, cwd, isShared, isApp = () => false) {
  let dir = cwd;
  for (const words of shellSegments(cmd.split("<<")[0])) {
    if (words[0] === "cd" && words[1]) {
      const target = words[1].replace(/^~(?=\/|$)/, process.env.HOME || "~");
      dir = target.startsWith("/") ? target : join(dir, target);
      continue;
    }
    while (/^\w+=/.test(words[0] || "")) words.shift();
    if (esSkillForzar(words) && words.includes("--forzar"))
      return { blocked: true, regla: "integrar-a-main", detalle: "relay skill_al_dia --forzar" };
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
  if ([join(SKILL, "scripts"), join(SKILL, "adapters", familia)].includes(dir)) return true;
  const ref = referenciaAyudante(ruta.split("/").pop(), familia);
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

export function isSubagentRolBlocked(tool, input) {
  if (tool !== "subagent" && tool !== "task") return false;
  return ROL_SUBAGENTE.test((input && input.description) || "");
}

