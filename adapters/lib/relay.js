// Punto único: toda invocación a scripts/ pasa por relay (RELAY-CLI).
// `relay.invoca()` en scripts/relay.py: ["python3", relayPy, modulo, ...args].
// LANZAR (adapters/opencode/lanzar.py) queda fuera: no vive en scripts/.
// DIST-MODO: `relayCmdPara` resuelve el ejecutable del proyecto leyendo la
// clave relay de su `.agent-relay/local.toml` (binario del proyecto o relayPy, lo de hoy).
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { modoRelay, rutaBinario } from "./gestion.js";

export function relayCmd(relayPy, modulo, ...args) {
  return ["python3", relayPy, modulo, ...args];
}

// Punto único JS (par de `relay.resuelve()` en scripts/relay.py): en modo
// binario el relay.pyz del proyecto (falla claro si falta, igual que
// Python); si no, relayPy salvo RELAY_PY (igual que Python: solo cambia
// el valor por defecto en modo código).
export function ejecutableRelay(projectDir, relayPy) {
  if (modoRelay(projectDir) === "binario") {
    const pyz = rutaBinario(projectDir);
    if (pyz && existsSync(pyz)) return ["python3", pyz];
    throw new Error(`modo binario sin ${pyz}: instala con el pyz`);
  }
  if (process.env.RELAY_PY) return ["python3", process.env.RELAY_PY];
  // The skill's native binary (<skill>/bin/relay, next to scripts/) runs the
  // migrated commands and routes the rest to Python itself; the Python CLI
  // alone rejects every native-only command (2026-12-09: `compromiso mios`
  // failed on every idle push).
  const nativo = relayBinario(relayPy);
  if (nativo) return [nativo];
  return ["python3", relayPy];
}

// <skill>/bin/relay for <skill>/scripts/relay.py, when it is installed.
export function relayBinario(relayPy) {
  const nativo = join(dirname(dirname(relayPy)), "bin", "relay");
  return existsSync(nativo) ? nativo : null;
}

export function relayCmdPara(projectDir, relayPy, modulo, ...args) {
  return [...ejecutableRelay(projectDir, relayPy), modulo, ...args];
}
