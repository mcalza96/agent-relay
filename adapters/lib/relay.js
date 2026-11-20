// Punto único: toda invocación a scripts/ pasa por relay (RELAY-CLI).
// `relayCmd(relayPy, modulo, ...args)` arma el argv con la misma forma que
// `relay.invoca()` en scripts/relay.py: ["python3", relayPy, modulo, ...args].
// LANZAR (adapters/opencode/lanzar.py) queda fuera: no vive en scripts/.
export function relayCmd(relayPy, modulo, ...args) {
  return ["python3", relayPy, modulo, ...args];
}
