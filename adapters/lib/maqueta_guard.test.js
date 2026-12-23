// Only the owner approves a maqueta: no agent session runs
// `relay maqueta aprobar` (the same protection as `relay away on`).
import { strict as assert } from "node:assert";
import test from "node:test";
import { enforceMaquetaAprobarSoloDueno, isMaquetaAprobar } from "./shell_guard.js";

test("approving_a_maqueta_from_an_agent_shell_is_blocked", () => {
  assert.equal(isMaquetaAprobar("relay maqueta aprobar /g maquetas/ejemplo.html"), true);
  assert.equal(isMaquetaAprobar("cd /g && relay maqueta aprobar /g maquetas/ejemplo.html"), true);
  assert.equal(isMaquetaAprobar("relay maqueta estado /g"), false);
  assert.equal(isMaquetaAprobar("echo relay maqueta aprobar /g maquetas/ejemplo.html"), false);
  const evento = {
    tool: "shell", sessionID: "sesion-dev",
    input: { command: "relay maqueta aprobar /g maquetas/ejemplo.html" },
  };
  assert.throws(
    () => enforceMaquetaAprobarSoloDueno("/no/existe", evento),
    /maqueta-aprobar-solo-dueno/,
  );
});
