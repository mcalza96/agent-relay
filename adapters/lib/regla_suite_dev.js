// FULL-SUITE-DEV: the full suite is gate-only. In a dev session the shared
// guard refuses any command carrying a full-suite fragment and names the
// selection command to run instead. The fragment list and the selection hint
// come from `[suite-dev]` in `.agent-relay/proyecto.toml`: no command list
// lives here, so the rule stays language-agnostic. A segment that selects
// (`-p`, `--package`, `--test`) passes the full-suite check. With
// `[suite-dev] marcadores` set, a segment that starts with a `[tests] runner`
// prefix and carries none of those markers is a whole-crate suite and is
// refused too, selection flags notwithstanding; a `<...>` placeholder in a
// marker matches one word that does not start with a dash. Without the key
// the rule behaves as before. Only dev worktrees are gated: anywhere else
// (the main checkout, CI, the gate itself) the rule abstains.
import { devWorktree } from "./gestion.js";
import { logBloqueo, shellSegments } from "./shell_guard.js";
import { listaDeSeccion, proyectoSeccion, valorDeSeccion } from "./toml_seccion.js";

export const FULL_SUITE_DEV_RULE = "full-suite-dev";
const CONFIG_SECTION = "suite-dev";
const TESTS_SECTION = "tests";

// A segment carrying one of these only runs the selected subset, never the
// full run. `--package` is the long form of `-p`. The lookahead keeps
// `--test-threads` and friends from counting as a selection.
const SELECTION_RE = /(^|\s)(-p|--package|--test)(?=[\s=]|$)/;

function collapseSpaces(text) {
  return String(text || "").replace(/\s+/g, " ").trim();
}

function escapeRe(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

// One configured marker against one segment. Without a placeholder it is a
// plain substring; a `<...>` placeholder matches a single word that does
// not start with a dash (a test name after a `--` separator, never a flag).
export function markerMatches(segment, marker) {
  const m = collapseSpaces(marker);
  if (!m || !/<[^>]*>/.test(m)) return Boolean(m) && segment.includes(m);
  const pattern = m.split(/<[^>]*>/).map(escapeRe).join("[^\\s-][^\\s]*");
  return new RegExp(pattern).test(segment);
}

// The runner prefix a segment starts with (after env assignments), or null.
function runnerHit(segment, runners) {
  const texto = segment
    .split(" ")
    .filter((w) => w && !/^[A-Za-z_][A-Za-z0-9_]*=/.test(w))
    .join(" ");
  if (!texto) return null;
  return runners.find((r) => texto === r || texto.startsWith(`${r} `)) || null;
}

// Reads `[suite-dev]` from the project config. Null when the file, the
// section, or a non-empty `completa` list is missing: the rule then abstains
// instead of blocking on a doubt. `marcadores` and the `[tests] runner`
// prefixes ride along; either list empty disables the crate-suite check.
export function suiteDevConfig(projectDir) {
  const cuerpo = proyectoSeccion(projectDir, CONFIG_SECTION);
  if (cuerpo === null) return null;
  const full = listaDeSeccion(cuerpo, "completa").map(collapseSpaces).filter(Boolean);
  if (!full.length) return null;
  const marcadores = listaDeSeccion(cuerpo, "marcadores").map(collapseSpaces).filter(Boolean);
  const tests = proyectoSeccion(projectDir, TESTS_SECTION);
  const runners =
    tests === null ? [] : listaDeSeccion(tests, "runner").map(collapseSpaces).filter(Boolean);
  return { full, hint: valorDeSeccion(cuerpo, "seleccion"), marcadores, runners };
}

// First refused fragment matched by any segment of the command, or null.
// Without markers/runners this is the historical check: a selection segment
// never matches, whatever else it carries. With both lists configured, a
// runner segment with no filter marker matches (its full fragment when it
// carries one, else the runner prefix), and a marker always lets a segment
// pass: it runs only the filtered subset.
export function fullSuiteFragment(command, full, opciones = {}) {
  const marcadores = (opciones.marcadores || []).map(collapseSpaces).filter(Boolean);
  const runners = (opciones.runners || []).map(collapseSpaces).filter(Boolean);
  const crateMode = marcadores.length > 0 && runners.length > 0;
  if ((!full || !full.length) && !crateMode) return null;
  for (const words of shellSegments(String(command || "").split("<<")[0])) {
    const segment = collapseSpaces(words.join(" "));
    if (!segment) continue;
    const hit = (full || []).find((fragment) => fragment && segment.includes(fragment)) || null;
    if (crateMode) {
      if (marcadores.some((m) => markerMatches(segment, m))) continue;
      const runner = runnerHit(segment, runners);
      if (runner) return hit || runner;
      if (hit && !SELECTION_RE.test(segment)) return hit;
      continue;
    }
    if (SELECTION_RE.test(segment)) continue;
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
  const fragment = fullSuiteFragment(command, config.full, {
    marcadores: config.marcadores,
    runners: config.runners,
  });
  if (fragment === null) return;
  logBloqueo(root, event.sessionID || "unknown", command, FULL_SUITE_DEV_RULE, fragment);
  const instead = config.hint
    ? `Run the selection instead: \`${config.hint}\`.`
    : `Run the selection from [${CONFIG_SECTION}] seleccion in .agent-relay/proyecto.toml instead.`;
  throw new Error(
    `bloqueado: ${FULL_SUITE_DEV_RULE} (${fragment}). The full suite runs only in the gate. ${instead}`
  );
}
