// FULL-SUITE-DEV: the full suite is gate-only. In a dev session the shared
// guard refuses any command carrying a full-suite fragment and names the
// selection command to run instead. The fragment list and the selection hint
// come from `[suite-dev]` in `.agent-relay/proyecto.toml`: no command list
// lives here, so the rule stays language-agnostic. A segment that selects
// (`-p`, `--package`, `--test`) always passes, even when it also carries a
// full-suite fragment. Only dev worktrees are gated: anywhere else (the main
// checkout, CI, the gate itself) the rule abstains.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { devWorktree } from "./gestion.js";
import { logBloqueo, shellSegments } from "./shell_guard.js";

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
  let text;
  try {
    text = readFileSync(join(projectDir || ".", ".agent-relay", "proyecto.toml"), "utf8");
  } catch {
    return null;
  }
  let inSection = false;
  const body = [];
  for (const line of text.split("\n")) {
    const header = line.match(/^\s*\[([^\]]+)\]\s*(?:#.*)?$/);
    if (header) {
      inSection = header[1].trim() === CONFIG_SECTION;
      continue;
    }
    if (inSection) body.push(line);
  }
  if (!body.length) return null;
  const joined = body.join("\n");
  const full = [];
  const assignAt = joined.search(/(^|\n)\s*completa\s*=/);
  if (assignAt >= 0) {
    const open = joined.indexOf("[", assignAt);
    if (open >= 0) {
      const fragments = [];
      let i = open + 1, quote = null, current = "", closed = false;
      while (i < joined.length) {
        const c = joined[i];
        if (quote) {
          if (c === quote) {
            fragments.push(current);
            current = "";
            quote = null;
          } else current += c;
        } else if (c === '"' || c === "'") quote = c;
        else if (c === "]") {
          closed = true;
          break;
        }
        i++;
      }
      if (closed)
        for (const fragment of fragments) {
          const clean = collapseSpaces(fragment);
          if (clean) full.push(clean);
        }
    }
  }
  if (!full.length) return null;
  const hint = joined.match(/(^|\n)\s*seleccion\s*=\s*"([^"]*)"/) ||
    joined.match(/(^|\n)\s*seleccion\s*=\s*'([^']*)'/);
  return { full, hint: hint ? hint[2].trim() || null : null };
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
