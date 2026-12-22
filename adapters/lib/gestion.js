// Un solo punto de resolución para JS (par de gestion.py).
// Lee AGENT_RELAY_GESTION / GESTION del entorno y la config del proyecto (gestion = "gestion").
// Por defecto es la raíz del repo. Uso: raizGestion(repo) -> /abs/path
import { readFileSync, existsSync } from "node:fs";
import { dirname, join, resolve, isAbsolute, normalize } from "node:path";

const ENV_VARS = ["AGENT_RELAY_GESTION", "GESTION"];
// Mismo orden que core/config.leer: local (instalación) y proyecto antes que el
// `.scrum.toml` sin migrar, que solo se lee como reserva (CONFIG-RETIRO).
const CONFIG_NAMES = [".agent-relay/local.toml", ".agent-relay/proyecto.toml", ".scrum.toml", "scrum.toml"];

function fromEnv() {
  for (const k of ENV_VARS) {
    const v = process.env[k];
    if (v !== undefined && v !== null && String(v).trim() !== "") return String(v).trim();
  }
  return null;
}

function fromFile(repo) {
  for (const name of CONFIG_NAMES) {
    const p = join(repo, name);
    if (!existsSync(p)) continue;
    try {
      const txt = readFileSync(p, "utf8");
      for (const line of txt.split("\n")) {
        let m = line.match(/^\s*gestion\s*=\s*["']([^"']+)["']\s*(?:#.*)?$/);
        if (m) return m[1].trim();
        m = line.match(/^\s*gestion\s*=\s*([A-Za-z0-9._\/-]+)\s*(?:#.*)?$/);
        if (m) return m[1].trim();
      }
    } catch {}
  }
  return null;
}

// Ficha que `relay dev_worktree` deja en el gitdir de cada worktree de dev; null si no es uno.
export function devWorktree(base) {
  try {
    const pointer = readFileSync(join(base, ".git"), "utf8").trim();
    if (!pointer.startsWith("gitdir: ")) return null;
    const gitdir = resolve(base, pointer.slice(8));
    return JSON.parse(readFileSync(join(gitdir, "scrum-dev.json"), "utf8"));
  } catch { return null; }
}

const managedGestion = base => devWorktree(base)?.gestion || null;

// `sesion = ["cookie", ...]` en la config del proyecto: lo que solo aparece al iniciar sesión a mano.
export function sesionTokens(repo) {
  for (const name of CONFIG_NAMES) {
    try {
      const m = readFileSync(join(repo, name), "utf8").match(/^\s*sesion\s*=\s*\[([^\]]*)\]/m);
      if (m) return [...m[1].matchAll(/["']([^"']+)["']/g)].map(x => x[1]);
    } catch {}
  }
  return [];
}

// DIST-MODO: cada proyecto declara si corre con el binario o desde el código.
// `relay = "binario"` (o una ruta a un .pyz) activa el binario y solo
// `relay = "codigo"` (o la ausencia de la clave) vale lo de hoy; cualquier
// otro valor es un error explícito (par de gestion.py).
const RELAY_RE = /^\s*relay\s*=\s*(?:"([^"]+)"|'([^']+)'|(\/?[A-Za-z0-9._/-]+))\s*(?:#.*)?$/m;

export function relayCrudo(repo) {
  for (const name of CONFIG_NAMES) {
    try {
      for (const line of readFileSync(join(repo, name), "utf8").split("\n")) {
        const m = line.match(RELAY_RE);
        if (m) {
          const valor = (m[1] || m[2] || m[3] || "").trim();
          if (valor) return valor;
        }
      }
    } catch {}
  }
  return null;
}

export function modoRelay(repo) {
  const crudo = relayCrudo(repo);
  if (crudo === null) return "codigo";
  if (crudo.toLowerCase() === "binario" || crudo.endsWith(".pyz")) return "binario";
  if (crudo.toLowerCase() === "codigo") return "codigo";
  throw new Error(`relay = ${JSON.stringify(crudo)} desconocido: usa "binario", "codigo" o una ruta a un .pyz`);
}

export const BINARIO = "relay.pyz"; // el binario vive en la raíz del proyecto

export function rutaBinario(repo) {
  if (modoRelay(repo) !== "binario") return null;
  const crudo = relayCrudo(repo) || "";
  if (crudo.endsWith(".pyz")) {
    if (isAbsolute(crudo)) return normalize(crudo);
    return normalize(join(resolve(repo), crudo));
  }
  return join(resolve(repo), BINARIO);
}

// The project root above `dir`: the nearest ancestor (itself included) with
// a project config or a `.git` (directory or worktree pointer). Hooks pass
// the tool's cwd, which may be a subdirectory: reading the config only there
// took the subdirectory for the root, so the PO was not recognized and
// `copia-repo` blocked it. Without any marker `dir` stays as given.
export function raizProyecto(dir) {
  const start = resolve(dir);
  for (let d = start; ; ) {
    if (existsSync(join(d, ".git")) || CONFIG_NAMES.some(n => existsSync(join(d, n)))) return d;
    const up = dirname(d);
    if (up === d) return start;
    d = up;
  }
}

// Checkout principal de un worktree enlazado: el `.git` nombra su gitdir y
// el `commondir` de ese gitdir nombra el common dir (<principal>/.git).
function checkoutPrincipal(base) {
  try {
    const pointer = readFileSync(join(base, ".git"), "utf8").trim();
    if (!pointer.startsWith("gitdir:")) return null;
    const gitdir = resolve(base, pointer.slice(7).trim());
    const comun = resolve(gitdir, readFileSync(join(gitdir, "commondir"), "utf8").trim());
    const dueno = dirname(comun);
    return normalize(dueno) === normalize(base) ? null : dueno;
  } catch { return null; }
}

// Sin `local.toml` propio (gitignored: un worktree nuevo no lo trae), la
// gestión se hereda del checkout principal, resuelta contra él.
function gestionDelCheckoutPrincipal(base) {
  if (existsSync(join(base, ".agent-relay/local.toml"))) return null;
  const dueno = checkoutPrincipal(base);
  if (dueno == null) return null;
  if (!existsSync(join(dueno, ".agent-relay/local.toml"))) return null;
  const raw = fromFile(dueno);
  if (raw == null) return null;
  if (raw === "." || raw === "./" || raw === "") return dueno;
  return isAbsolute(raw) ? normalize(raw) : normalize(join(dueno, raw));
}

export function raizGestion(repo) {
  const base = raizProyecto(repo);
  let raw = fromEnv();
  if (raw == null) raw = managedGestion(base);
  if (raw == null) raw = fromFile(base);
  if (raw == null) {
    const heredada = gestionDelCheckoutPrincipal(base);
    if (heredada != null) return heredada;
  }
  if (raw == null || raw === "." || raw === "./" || raw === "") return base;
  if (isAbsolute(raw)) return normalize(raw);
  return normalize(join(base, raw));
}

export function inboxRoot(repo) { return join(raizGestion(repo), "inbox"); }
export function focusRoot(repo) { return join(raizGestion(repo), "focus"); }
