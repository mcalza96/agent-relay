// FULL-SUITE-DEV: the full suite is gate-only. In a dev session the shared
// guard refuses any command carrying a full-suite fragment and names the
// selection command to run instead. The fragment list and the selection hint
// come from `[suite-dev]` in `.agent-relay/proyecto.toml`: no command list
// lives here, so the rule stays language-agnostic. A segment that selects
// (`-p`, `--package`, `--test`) always passes, even when it also carries a
// full-suite fragment. Only dev worktrees are gated: anywhere else (the main
// checkout, CI, the gate itself) the rule abstains.
import { devWorktree } from "./gestion.js";
import { logBloqueo, shellSegments } from "./shell_guard.js";
import { listaDeSeccion, proyectoSeccion, valorDeSeccion } from "./toml_seccion.js";

export const FULL_SUITE_DEV_RULE = "full-suite-dev";
const CONFIG_SECTION = "suite-dev";

// A segment carrying one of these only runs the selected subset, never the
// full run. `--package` is the long form of `-p`. The lookahead keeps
// `--test-threads` and friends from counting as a selection.
const SELECTION_RE = /(^|\s)(-p|--package|--test)(?=[\s=]|$)/;

function collapseSpaces(text) {
  return String(text || "").replace(/\s+/g, " ").trim();
}

// Reads `[suite-dev]` from the project config. Null when the file, the
// section, or a non-empty `completa` list is missing: the rule then abstains
// instead of blocking on a doubt.
export function suiteDevConfig(projectDir) {
  const cuerpo = proyectoSeccion(projectDir, CONFIG_SECTION);
  if (cuerpo === null) return null;
  const full = listaDeSeccion(cuerpo, "completa").map(collapseSpaces).filter(Boolean);
  if (!full.length) return null;
  return { full, hint: valorDeSeccion(cuerpo, "seleccion") };
}

// First full-suite fragment matched by any segment of the command, or null.
// Selection segments never match, whatever else they carry.
export function fullSuiteFragment(command, full) {
  if (!full || !full.length) return null;
  for (const words of shellSegments(String(command || "").split("<<")[0])) {
    const segment = collapseSpaces(words.join(" "));
    if (!segment || SELECTION_RE.test(segment)) continue;
    const hit = full.find((fragment) => fragment && segment.includes(fragment));
    if (hit) return hit;
  }
  return null;
}

export function enforceSuiteDev(root, event, projectDir) {
  if (event.tool !== "shell" && event.tool !== "bash") return;
  if (!devWorktree(projectDir)) return;
  const config = suiteDevConfig(projectDir);
  if (!config) return;
  const command = event.input?.command || "";
  const fragment = fullSuiteFragment(command, config.full);
  if (fragment === null) return;
  logBloqueo(root, event.sessionID || "unknown", command, FULL_SUITE_DEV_RULE, fragment);
  const instead = config.hint
    ? `Run the selection instead: \`${config.hint}\`.`
    : `Run the selection from [${CONFIG_SECTION}] seleccion in .agent-relay/proyecto.toml instead.`;
  throw new Error(
    `bloqueado: ${FULL_SUITE_DEV_RULE} (${fragment}). The full suite runs only in the gate. ${instead}`
  );
}
