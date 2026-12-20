// TESTS-EN-EL-HOOK guard tests: in a dev session a configured test run is
// rewritten so the complete output lands in a worktree file while the
// harness sees the dev's own filter plus the core summary; the exit code
// stays the test runner's. The runner comes from `[tests] runner`, never
// from a language baked in this code. The rewrite goes through
// `aplicarReglasCompartidas`, the same entry every harness calls, and the
// wrapped command is executed for real.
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
  testsRunner,
  wrapTestCommand,
} from "./filtered_tests.js";
import { aplicarReglasCompartidas } from "./shell_guard.js";

const RUNNER = ["cargo nextest run", "cargo test"];

function configDeTests(runner = RUNNER) {
  return `[tests]\nrunner = [${runner.map((r) => `"${r}"`).join(", ")}]\n`;
}

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev({ config = configDeTests() } = {}) {
  const base = mkdtempSync(join(tmpdir(), "filtered-tests-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  writeFileSync(join(repo, ".agent-relay", "proyecto.toml"), config);
  const root = join(base, "inbox");
  mkdirSync(root, { recursive: true });
  return { base, repo, root };
}

// A stub executable on its own dir.
function bin(name, body) {
  const dir = mkdtempSync(join(tmpdir(), `filtered-tests-bin-${name}-`));
  writeFileSync(join(dir, name), `#!/bin/sh\n${body}`, { mode: 0o755 });
  return dir;
}

function ejecutar(command, env, cwd) {
  try {
    return {
      code: 0,
      output: execFileSync("sh", ["-c", command], { encoding: "utf8", env, cwd }),
    };
  } catch (err) {
    return { code: err.status, output: String(err.stdout || "") };
  }
}

const shell = (command) => ({ tool: "shell", sessionID: "t", input: { command } });

test("the configured runner decides what a test command is", () => {
  assert.equal(isTestCommand("cargo test -p relay-core", RUNNER), true);
  assert.equal(isTestCommand("cargo nextest run --profile ci -p relay-core", RUNNER), true);
  assert.equal(isTestCommand("RUST_BACKTRACE=1 cargo test -p relay-core lectura", RUNNER), true);
  assert.equal(isTestCommand("cargo test -p relay-core", ["pytest"]), false);
  assert.equal(isTestCommand("pytest -k lectura", ["pytest"]), true);
  assert.equal(isTestCommand("cargo build -p relay-core", RUNNER), false);
  assert.equal(isTestCommand("git status", RUNNER), false);
  assert.equal(isTestCommand("", RUNNER), false);
});

test("testsRunner reads [tests] runner and abstains without it", () => {
  const { repo } = scratchDev();
  assert.deepEqual(testsRunner(repo), RUNNER);
  const sin = scratchDev({ config: "[topes]\n" });
  assert.deepEqual(testsRunner(sin.repo), []);
  const vacio = scratchDev({ config: "[tests]\nrunner = []\n" });
  assert.deepEqual(testsRunner(vacio.repo), []);
});

test("managed output and non-filter tails are left alone", () => {
  assert.equal(
    isTestCommand("cargo test -p relay-core > /tmp/suite.txt 2>&1", RUNNER),
    false,
  );
  assert.equal(isTestCommand("cargo test -p a | tail -n 1; echo fin", RUNNER), false);
  assert.equal(
    isTestCommand(wrapTestCommand("cargo test -p a", "/tmp/relay-tests-t.log", { runner: RUNNER }), RUNNER),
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
  assert.ok(event.input.command.includes("tests resumen"), event.input.command);
  assert.ok(event.input.command.includes(".agent-relay/tests/t.log"), event.input.command);
});

test("the shared guard still refuses the full suite before wrapping", () => {
  const { repo, root } = scratchDev({
    config:
      configDeTests() +
      '[suite-dev]\ncompleta = ["cargo test --workspace"]\nseleccion = "cargo test -p x"\n',
  });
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

test("a piped run keeps its filter and the complete log, and calls the core", () => {
  const { repo } = scratchDev();
  const binDir = bin(
    "cargo",
    "echo 'linea uno'\necho 'linea dos FAILED'\necho 'linea tres'\necho 'linea cuatro panic'\nexit 1\n",
  );
  const relayDir = bin("relay", 'echo "RESUMEN $@"\n');
  process.env.AGENT_RELAY_RELAY = JSON.stringify([join(relayDir, "relay")]);
  let event;
  try {
    event = shell("cargo test -p a 2>&1 | tail -n 2");
    enforceFilteredTests(join(repo, "..", "inbox"), event, repo);
  } finally {
    delete process.env.AGENT_RELAY_RELAY;
  }
  const { code, output } = ejecutar(event.input.command, {
    ...process.env,
    PATH: `${binDir}${delimiter}${process.env.PATH}`,
  });
  assert.equal(code, 1, `the runner exit code survives the wrapper:\n${output}`);
  assert.ok(output.includes("linea tres") && output.includes("linea cuatro panic"), output);
  assert.ok(!output.includes("linea uno"), `the dev filter still trims:\n${output}`);
  assert.ok(output.includes("RESUMEN tests resumen --log"), output);
  const log = readFileSync(join(repo, ".agent-relay", "tests", "t.log"), "utf8");
  assert.ok(log.includes("linea uno") && log.includes("linea dos FAILED"), log);
  assert.equal(
    readFileSync(join(repo, ".agent-relay", "tests", ".gitignore"), "utf8"),
    "*\n",
    "the log directory ignores itself",
  );
});

test("cd … && is followed into the log", () => {
  const { repo } = scratchDev();
  const sub = join(repo, "sub");
  mkdirSync(sub);
  const binDir = bin("cargo", "pwd\nexit 1\n");
  const relayDir = bin("relay", "exit 0\n");
  process.env.AGENT_RELAY_RELAY = JSON.stringify([join(relayDir, "relay")]);
  let event;
  try {
    event = shell("cd sub && cargo test -p a | tail -n 1");
    enforceFilteredTests(join(repo, "..", "inbox"), event, repo);
  } finally {
    delete process.env.AGENT_RELAY_RELAY;
  }
  const { output } = ejecutar(
    event.input.command,
    { ...process.env, PATH: `${binDir}${delimiter}${process.env.PATH}` },
    repo,
  );
  assert.ok(output.includes(sub), `the run kept its directory:\n${output}`);
  const log = readFileSync(join(repo, ".agent-relay", "tests", "t.log"), "utf8");
  assert.ok(log.includes(sub), log);
});

test("without relay the hook says so and still shows the failures", () => {
  const { repo } = scratchDev();
  const binDir = bin("cargo", "echo 'ok uno'\necho 'roja FAILED'\nexit 1\n");
  process.env.AGENT_RELAY_RELAY = JSON.stringify(["/nonexistent/relay-xyz"]);
  let event;
  try {
    event = shell("cargo test -p a");
    enforceFilteredTests(join(repo, "..", "inbox"), event, repo);
  } finally {
    delete process.env.AGENT_RELAY_RELAY;
  }
  const { code, output } = ejecutar(event.input.command, {
    ...process.env,
    PATH: `${binDir}${delimiter}${process.env.PATH}`,
  });
  assert.equal(code, 1);
  assert.ok(output.includes("[tests] sin resumen: relay no está disponible"), output);
  assert.ok(output.includes("roja FAILED"), output);
});
