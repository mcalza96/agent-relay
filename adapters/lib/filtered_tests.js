// FILTERED-TESTS: a dev test command in a dev worktree leaves its full
// output in a file and only returns failures plus the summary line, so a
// red selection costs lines, not a whole suite log. The shared pre-tool
// hook rewrites the command before the harness runs it, which keeps the
// rule identical in every harness (opencode, claude, codex all call
// `aplicarReglasCompartidas`). The kept markers are the ones
// `references/test-speed.md` ("Run once, then filter") already uses, so
// the recipe and the enforcement agree.
import { tmpdir } from "node:os";
import { join } from "node:path";
import { devWorktree } from "./gestion.js";
import { shellSegments } from "./shell_guard.js";

// Cargo markers that survive the filter: failing tests, the `failures:`
// list header, panic locations, compile errors, and the summary lines an
// all-green run reduces to.
export const TEST_OUTPUT_PATTERN =
  "FAILED|panicked at|^failures:|test result:|^error";

// Marker the wrapper prints, so a retry never wraps an already wrapped
// command.
export const FULL_LOG_MARKER = "salida completa en";

function isEnvAssignment(word) {
  return /^[A-Za-z_][A-Za-z0-9_]*=/.test(word);
}

// One shell segment runs the test runner: `cargo test ...`,
// `cargo nextest ...`, or bare `nextest ...`, after env assignments.
function isTestSegment(words) {
  const argv = words.filter((w) => w && !isEnvAssignment(w));
  if (argv.length < 2) return false;
  const program = argv[0].split("/").pop();
  if (program === "nextest") return true;
  if (program !== "cargo") return false;
  return argv[1] === "test" || argv[1] === "nextest";
}

// True for a bare test invocation the dev expects back inline: no
// redirect, pipeline, or heredoc of its own (the dev already manages
// that output), and not wrapped by a previous hook pass.
export function isTestCommand(command) {
  const text = String(command || "");
  if (!text.trim() || /[>|]/.test(text) || text.includes(FULL_LOG_MARKER)) return false;
  try {
    return shellSegments(text).some(isTestSegment);
  } catch {
    return false;
  }
}

function shellQuote(value) {
  return `'${String(value).replace(/'/g, `'\\''`)}'`;
}

// Rewrites `<command>` so the full output lands in `logFile` while the
// harness only sees failures plus the summary; the exit code stays the
// test runner's, so red still looks red.
export function wrapTestCommand(command, logFile) {
  const log = shellQuote(logFile);
  const pattern = shellQuote(TEST_OUTPUT_PATTERN);
  return (
    `{ ${command}; } > ${log} 2>&1; codigo=$?; ` +
    `echo "exit=$codigo (${FULL_LOG_MARKER} ${log})"; ` +
    `grep -nE ${pattern} ${log}; exit $codigo`
  );
}

function logFileFor(sessionID) {
  const sid = String(sessionID || "unknown").replace(/[^A-Za-z0-9._-]/g, "_");
  return join(tmpdir(), `relay-tests-${sid}.log`);
}

// Shared pre-tool hook: rewrite dev test commands in place. Fail-open
// (never throws): on any doubt the command runs as the dev wrote it.
export function enforceFilteredTests(root, event, projectDir) {
  try {
    if (event?.tool !== "shell" && event?.tool !== "bash") return;
    if (!devWorktree(projectDir)) return;
    const command = event?.input?.command || "";
    if (!isTestCommand(command)) return;
    event.input = {
      ...event.input,
      command: wrapTestCommand(command, logFileFor(event.sessionID)),
    };
  } catch {
    // Fail-open: an unwrapped test run is the status quo, never a block.
  }
}
