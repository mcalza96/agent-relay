// FILTERED-TESTS guard tests: in a dev session the shared guard rewrites
// a bare test command so the full output lands in a file while the harness
// only sees failures plus the summary line; the exit code stays the test
// runner's. The rewrite goes through `aplicarReglasCompartidas`, the same
// entry every harness calls, and the wrapped command is executed for real.
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";
import assert from "node:assert/strict";
import {
  FULL_LOG_MARKER,
  enforceFilteredTests,
  isTestCommand,
  wrapTestCommand,
} from "./filtered_tests.js";
import { aplicarReglasCompartidas } from "./shell_guard.js";

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "filtered-tests-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  const root = join(base, "inbox");
  mkdirSync(root, { recursive: true });
  return { base, repo, root };
}

const shell = (command) => ({ tool: "shell", sessionID: "t", input: { command } });

test("bare cargo test and nextest commands are test commands", () => {
  assert.equal(isTestCommand("cargo test -p relay-core"), true);
  assert.equal(isTestCommand("cargo nextest run --profile ci -p relay-core"), true);
  assert.equal(isTestCommand("nextest run -p relay-core"), true);
  assert.equal(isTestCommand("RUST_BACKTRACE=1 cargo test -p relay-core lectura"), true);
});

test("managed output, pipelines, and other commands are left alone", () => {
  assert.equal(isTestCommand("cargo test -p relay-core > /tmp/suite.txt 2>&1"), false);
  assert.equal(isTestCommand("cargo test -p relay-core | tail -n 5"), false);
  assert.equal(isTestCommand("cargo build -p relay-core"), false);
  assert.equal(isTestCommand("git status"), false);
  assert.equal(isTestCommand(""), false);
  assert.equal(
    isTestCommand(wrapTestCommand("cargo test -p a", "/tmp/relay-tests-t.log")),
    false,
    "an already wrapped command never wraps twice",
  );
});

test("the shared guard wraps a selection run in a dev worktree", () => {
  const { repo, root } = scratchDev();
  const event = shell("cargo test -p relay-core");
  aplicarReglasCompartidas(root, event, repo);
  assert.ok(event.input.command.includes(FULL_LOG_MARKER), event.input.command);
  assert.ok(event.input.command.includes("cargo test -p relay-core"), event.input.command);
  assert.ok(event.input.command.includes("grep -nE"), event.input.command);
});

test("the shared guard still refuses the full suite before wrapping", () => {
  const { repo, root } = scratchDev();
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  writeFileSync(
    join(repo, ".agent-relay", "proyecto.toml"),
    '[suite-dev]\ncompleta = ["cargo test --workspace"]\nseleccion = "cargo test -p x"\n',
  );
  assert.throws(
    () => aplicarReglasCompartidas(root, shell("cargo test --workspace"), repo),
    (err) => err.message.startsWith("bloqueado: full-suite-dev"),
  );
});

test("outside a dev worktree the command runs as written", () => {
  const plain = mkdtempSync(join(tmpdir(), "filtered-tests-plain-"));
  const event = shell("cargo test -p relay-core");
  enforceFilteredTests(plain, event, plain);
  assert.equal(event.input.command, "cargo test -p relay-core");
});

test("the wrapped command returns only failures plus the summary", () => {
  const { repo } = scratchDev();
  const bin = mkdtempSync(join(tmpdir(), "filtered-tests-bin-"));
  // Stub cargo: a mixed log (green noise, one failure, panic, summary)
  // with the failing exit code of the real runner.
  writeFileSync(
    join(bin, "cargo"),
    "#!/bin/sh\n" +
      "echo 'running 3 tests'\n" +
      "echo 'test ok_one ... ok'\n" +
      "echo 'test broken ... FAILED'\n" +
      "echo 'failures:'\n" +
      "echo '    broken'\n" +
      "echo \"thread 'worker' panicked at src/queue.rs:12:3:\"\n" +
      "echo 'test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured'\n" +
      "exit 1\n",
    { mode: 0o755 },
  );
  const event = shell("cargo test -p relay-core");
  enforceFilteredTests(join(repo, "..", "inbox"), event, repo);
  const env = { ...process.env, PATH: `${bin}${delimiter}${process.env.PATH}` };
  let output = "";
  let code = -1;
  try {
    output = execFileSync("sh", ["-c", event.input.command], { encoding: "utf8", env });
    code = 0;
  } catch (err) {
    output = String(err.stdout || "");
    code = err.status;
  }
  assert.equal(code, 1, `the runner exit code survives the wrapper:\n${output}`);
  assert.ok(output.includes("test broken ... FAILED"), output);
  assert.ok(output.includes("test result: FAILED"), output);
  assert.ok(output.includes("panicked at src/queue.rs:12:3:"), output);
  assert.ok(!output.includes("ok_one"), `passing lines stay in the file, not the context:\n${output}`);
  assert.ok(!output.includes("running 3 tests"), output);
  const log = output.match(/salida completa en '([^']+)'/)?.[1];
  assert.ok(log, `the wrapper names the full log:\n${output}`);
  const full = readFileSync(log, "utf8");
  assert.ok(full.includes("ok_one") && full.includes("running 3 tests"), full);
});
