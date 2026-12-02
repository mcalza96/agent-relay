// Punto único: toda invocación a scripts/ pasa por relay (RELAY-CLI).
// `relay.invoca()` en scripts/relay.py: ["python3", relayPy, modulo, ...args].
// LANZAR (adapters/opencode/lanzar.py) queda fuera: no vive en scripts/.
// DIST-MODO: `relayCmdPara` resuelve el ejecutable del proyecto leyendo la
// clave relay de su `.agent-relay/local.toml` (binario del proyecto o relayPy, lo de hoy).
import { existsSync } from "node:fs";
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
  return ["python3", process.env.RELAY_PY || relayPy];
}

export function relayCmdPara(projectDir, relayPy, modulo, ...args) {
  return [...ejecutableRelay(projectDir, relayPy), modulo, ...args];
}
