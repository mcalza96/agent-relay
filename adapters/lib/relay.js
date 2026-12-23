// Punto único: toda invocación al núcleo pasa por relay (RELAY-CLI).
// `relayCmdPara` resuelve el ejecutable (el binario nativo de la skill, o
// el calce RELAY_PY de los tests) y le suma el módulo y sus args.
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, dirname, join } from "node:path";

// Punto único JS: el calce RELAY_PY; si no, el binario nativo junto al ancla.
export function ejecutableRelay(ancla) {
  if (process.env.RELAY_PY) return ["python3", process.env.RELAY_PY];
  // The skill's native binary (<skill>/bin/relay) runs every command.
  const nativo = relayBinario(ancla);
  if (nativo) return [nativo];
  throw new Error(`sin binario relay junto a ${ancla}: corre relay install`);
}

// <skill>/bin/relay a partir del ancla (el propio binario o la raíz de la
// skill), cuando está instalado.
export function relayBinario(ancla) {
  const dir = dirname(ancla);
  const cand = basename(dir) === "bin" ? ancla : join(dirname(dir), "bin", "relay");
  return existsSync(cand) ? cand : null;
}

export function relayCmdPara(ancla, modulo, ...args) {
  return [...ejecutableRelay(ancla), modulo, ...args];
}

// The core executable a hook calls: the argv the launcher passes by
// environment (`AGENT_RELAY_RELAY`, a JSON list), else `relay` from PATH
// (the launcher leaves it there for its children).
export function relayArgv(env = process.env) {
  const crudo = env.AGENT_RELAY_RELAY;
  if (crudo) {
    try {
      const valor = JSON.parse(crudo);
      if (Array.isArray(valor) && valor.length && valor.every(x => typeof x === "string")) {
        return valor;
      }
    } catch {}
  }
  return ["relay"];
}

// Runs one hook call to the core, fail-open: a failure never stops the
// agent's turn. `argv` null means the event asked for nothing.
export function correrSinFallar(argv) {
  if (!argv) return;
  try {
    execFileSync(argv[0], argv.slice(1), {
      encoding: "utf8", timeout: 15000, stdio: ["ignore", "ignore", "ignore"],
    });
  } catch {}
}
