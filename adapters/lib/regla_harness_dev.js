// HARNESS-DEV-CONFIG (owner 2026-12-08): devs run on the harness `[roles.dev]` declares in
// `.agent-relay/proyecto.toml`. Only the PO's session may launch one with another `--harness`;
// the owner runs it by hand. No harness name lives here: it comes from the config.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { esSesionPo, logBloqueo, shellSegments } from "./shell_guard.js";

export function harnessDev(projectDir) {
  const ruta = join(projectDir || ".", ".agent-relay", "proyecto.toml");
  if (!existsSync(ruta)) return null;
  let seccion = "";
  for (const linea of readFileSync(ruta, "utf8").split("\n")) {
    const cab = linea.match(/^\s*\[([^\]]+)\]/);
    if (cab) { seccion = cab[1].trim(); continue; }
    const m = seccion === "roles.dev" && linea.match(/^\s*harness\s*=\s*"([^"]+)"/);
    if (m) return m[1];
  }
  return null;
}

// The `--harness` a launch asks for when it is not `dev`; null otherwise.
export function harnessAjeno(cmd, dev) {
  if (!dev) return null;
  for (const words of shellSegments(cmd.split("<<")[0])) {
    if (!words.includes("lanzar")) continue;
    for (let i = 0; i < words.length; i++) {
      const pedido = words[i] === "--harness" ? words[i + 1]
        : words[i].startsWith("--harness=") ? words[i].slice(10) : undefined;
      if (pedido !== undefined && pedido !== dev) return pedido || "(vacío)";
    }
  }
  return null;
}

export function enforceHarnessDev(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  const command = event.input?.command || "";
  const dev = harnessDev(projectDir);
  const pedido = harnessAjeno(command, dev);
  if (pedido === null || esSesionPo(root)) return;
  logBloqueo(root, event.sessionID || "unknown", command, "harness-dev", pedido);
  throw new Error(`bloqueado: harness-dev (--harness ${pedido}). Los devs corren en el harness de ` +
    `[roles.dev] (${dev}) de .agent-relay/proyecto.toml: relanza sin --harness. Otro harness solo ` +
    `con orden del dueño, que lo lanza él.`);
}
