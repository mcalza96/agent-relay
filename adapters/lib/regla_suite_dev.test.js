// FULL-SUITE-DEV guard tests: in a dev session the shared guard refuses the
// full suite and names the selection command; `-p` / `--test` always pass.
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import {
  FULL_SUITE_DEV_RULE,
  enforceSuiteDev,
  fullSuiteFragment,
  suiteDevConfig,
} from "./regla_suite_dev.js";
import { aplicarReglasCompartidas } from "./shell_guard.js";

const HERE = dirname(new URL(import.meta.url).pathname);
const REPO = resolve(HERE, "..", "..");
const FULL = ["cargo test --workspace", "cargo nextest run --workspace"];
const HINT = "cargo nextest run --profile ci -p <crate>";
const MARCADORES = ["-E", "--exact", "-- <test>", "test("];
const RUNNERS = ["cargo nextest run", "cargo test", "nextest run"];
const CRATE_OPTS = { marcadores: MARCADORES, runners: RUNNERS };

function writeConfig(repo, body) {
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "proyecto.toml"), body);
}

function configBody(full = FULL, hint = HINT, { marcadores, runners } = {}) {
  const list = full.map((f) => `"${f}"`).join(", ");
  let body = `[suite-dev]\ncompleta = [${list}]\n`;
  if (marcadores?.length)
    body += `marcadores = [${marcadores.map((m) => `"${m}"`).join(", ")}]\n`;
  body += `seleccion = "${hint}"\n`;
  if (runners?.length)
    body += `\n[tests]\nrunner = [${runners.map((r) => `"${r}"`).join(", ")}]\n`;
  return body;
}

function crateConfigBody() {
  return configBody(FULL, HINT, { marcadores: MARCADORES, runners: RUNNERS });
}

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev({ body = configBody(), inbox = true } = {}) {
  const base = mkdtempSync(join(tmpdir(), "suite-dev-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  writeConfig(repo, body);
  const root = join(base, "inbox");
  if (inbox) mkdirSync(root, { recursive: true });
  return { base, repo, root };
}

const shell = (command) => ({ tool: "shell", sessionID: "t", input: { command } });

test("fullSuiteFragment matches a configured fragment", () => {
  assert.equal(fullSuiteFragment("cargo test --workspace", FULL), FULL[0]);
  assert.equal(
    fullSuiteFragment("CARGO_BUILD_JOBS=6 cargo nextest run --workspace --profile ci", FULL),
    FULL[1],
  );
  assert.equal(fullSuiteFragment("cargo test -p relay-gate", FULL), null);
});

test("selection flags always pass, even next to a full-suite fragment", () => {
  for (const cmd of [
    "cargo test --workspace -p relay-gate",
    "cargo test --workspace --test unit",
    "cargo test --workspace --package relay-gate",
    "cargo nextest run --workspace -p relay-gate",
  ])
    assert.equal(fullSuiteFragment(cmd, FULL), null, cmd);
});

test("--test-threads is not a selection", () => {
  assert.equal(
    fullSuiteFragment("cargo test --workspace -- --test-threads=8", FULL),
    FULL[0],
  );
});

test("heredoc bodies and clean segments never match", () => {
  assert.equal(fullSuiteFragment("cat <<'EOF'\ncargo test --workspace\nEOF", FULL), null);
  assert.equal(fullSuiteFragment("cargo test -p a && cargo test --workspace", FULL), FULL[0]);
  assert.equal(fullSuiteFragment("git status", FULL), null);
  assert.equal(fullSuiteFragment("cargo test --workspace", []), null);
});

test("a crate suite without a filter marker matches in crate mode", () => {
  for (const cmd of [
    "cargo test -p relay-cli",
    "cargo nextest run -p relay-cli",
    "cargo nextest run --profile ci -p relay-cli",
    "CARGO_BUILD_JOBS=4 cargo test -p relay-cli",
    "cargo test -p relay-cli -- --test-threads=8",
    "cargo test -p relay-cli --test it",
  ])
    assert.ok(fullSuiteFragment(cmd, FULL, CRATE_OPTS), cmd);
  assert.equal(fullSuiteFragment("cargo test --workspace -p relay-gate", FULL, CRATE_OPTS), "cargo test --workspace");
});

test("filter markers pass in crate mode", () => {
  for (const cmd of [
    "cargo nextest run -p relay-cli -E 'test(x)'",
    "cargo test -p relay-cli --test it nombre -- --exact",
    "cargo test -p relay-cli -- nombre",
    "cargo nextest run -p relay-cli -E test(x)",
    "cargo test --workspace -E 'test(x)'",
  ])
    assert.equal(fullSuiteFragment(cmd, FULL, CRATE_OPTS), null, cmd);
});

test("suiteDevConfig reads fragments and hint, abstains without them", () => {
  const { repo } = scratchDev();
  assert.deepEqual(suiteDevConfig(repo), { full: FULL, hint: HINT, marcadores: [], runners: [] });
  const bare = scratchDev({ body: "[topes]\n" });
  assert.equal(suiteDevConfig(bare.repo), null);
  const empty = scratchDev({ body: "[suite-dev]\ncompleta = []\n" });
  assert.equal(suiteDevConfig(empty.repo), null);
  const single = scratchDev({
    body: "[suite-dev]\ncompleta = [\n  'cargo test --workspace',\n]\nseleccion = 'make one'\n",
  });
  assert.deepEqual(suiteDevConfig(single.repo), {
    full: ["cargo test --workspace"],
    hint: "make one",
    marcadores: [],
    runners: [],
  });
  assert.equal(suiteDevConfig(join(tmpdir(), "suite-dev-missing")), null);
});

test("enforceSuiteDev refuses the full suite with the selection command", () => {
  const { repo, root } = scratchDev();
  assert.throws(() => enforceSuiteDev(root, shell("cargo test --workspace"), repo), (err) => {
    assert.match(err.message, new RegExp(`bloqueado: ${FULL_SUITE_DEV_RULE}`));
    assert.match(err.message, new RegExp(FULL[0].replace(/[.*+?^${}()|[\]\\]/g, "\\$&")));
    assert.ok(err.message.includes(HINT));
    return true;
  });
  const log = readFileSync(join(root, ".bloqueos.log"), "utf8");
  assert.ok(log.includes(FULL_SUITE_DEV_RULE));
});

test("enforceSuiteDev passes selection, other tools, and non-dev trees", () => {
  const { repo, root } = scratchDev();
  enforceSuiteDev(root, shell("cargo test --workspace -p relay-gate"), repo);
  enforceSuiteDev(root, shell("cargo nextest run --workspace --test unit"), repo);
  enforceSuiteDev(root, { tool: "write", sessionID: "t", input: { path: "a" } }, repo);
  const plain = mkdtempSync(join(tmpdir(), "suite-dev-plain-"));
  mkdirSync(join(plain, ".agent-relay"), { recursive: true });
  writeConfig(plain, configBody());
  enforceSuiteDev(root, shell("cargo test --workspace"), plain);
  const unconfigured = scratchDev({ body: "[topes]\n" });
  enforceSuiteDev(unconfigured.root, shell("cargo test --workspace"), unconfigured.repo);
});

test("shared guard refuses the full suite in a dev session", () => {
  const { repo, root } = scratchDev();
  assert.throws(
    () => aplicarReglasCompartidas(root, shell("cargo test --workspace"), repo),
    (err) => {
      assert.match(err.message, new RegExp(`bloqueado: ${FULL_SUITE_DEV_RULE}`));
      assert.ok(err.message.includes(HINT));
      return true;
    },
  );
  aplicarReglasCompartidas(root, shell("cargo test -p relay-gate"), repo);
  aplicarReglasCompartidas(root, shell("cargo nextest run --profile ci --test unit"), repo);
});

test("suiteDevConfig reads marcadores and the [tests] runner prefixes", () => {
  const { repo } = scratchDev({ body: crateConfigBody() });
  assert.deepEqual(suiteDevConfig(repo), {
    full: FULL,
    hint: HINT,
    marcadores: MARCADORES,
    runners: RUNNERS,
  });
});

test("enforceSuiteDev refuses a crate suite in a dev worktree, with the selection command", () => {
  const { repo, root } = scratchDev({ body: crateConfigBody() });
  assert.throws(() => enforceSuiteDev(root, shell("cargo test -p relay-cli"), repo), (err) => {
    assert.match(err.message, new RegExp(`bloqueado: ${FULL_SUITE_DEV_RULE}`));
    assert.ok(err.message.includes(HINT));
    return true;
  });
  const log = readFileSync(join(root, ".bloqueos.log"), "utf8");
  assert.ok(log.includes(FULL_SUITE_DEV_RULE));
  // Filtered runs pass, and so does every other harness path.
  enforceSuiteDev(root, shell("cargo nextest run -p relay-cli -E 'test(x)'"), repo);
  enforceSuiteDev(root, shell("cargo test -p relay-cli --test it nombre -- --exact"), repo);
  enforceSuiteDev(root, shell("cargo test -p relay-cli -- nombre"), repo);
  // Outside a dev worktree the crate suite passes.
  const plain = mkdtempSync(join(tmpdir(), "suite-dev-plain-"));
  writeConfig(plain, crateConfigBody());
  enforceSuiteDev(root, shell("cargo test -p relay-cli"), plain);
});

test("without marcadores (or without runners) a crate suite passes as before", () => {
  const noMarkers = scratchDev({ body: configBody(FULL, HINT, { runners: RUNNERS }) });
  enforceSuiteDev(noMarkers.root, shell("cargo test -p relay-cli"), noMarkers.repo);
  const noRunners = scratchDev({ body: configBody(FULL, HINT, { marcadores: MARCADORES }) });
  enforceSuiteDev(noRunners.root, shell("cargo test -p relay-cli"), noRunners.repo);
  const plain = scratchDev();
  enforceSuiteDev(plain.root, shell("cargo test -p relay-cli"), plain.repo);
});

test("shared guard refuses a crate suite in a dev session", () => {
  const { repo, root } = scratchDev({ body: crateConfigBody() });
  assert.throws(
    () => aplicarReglasCompartidas(root, shell("cargo test -p relay-cli"), repo),
    (err) => {
      assert.match(err.message, new RegExp(`bloqueado: ${FULL_SUITE_DEV_RULE}`));
      assert.ok(err.message.includes(HINT));
      return true;
    },
  );
  aplicarReglasCompartidas(root, shell("cargo nextest run -p relay-cli -E 'test(x)'"), repo);
});

test("no full-suite command list lives in the guard code", () => {
  const config = suiteDevConfig(REPO);
  assert.ok(config.full.length > 0);
  assert.ok(config.marcadores.length > 0);
  assert.ok(config.runners.length > 0);
  for (const source of ["regla_suite_dev.js", "shell_guard.js"]) {
    const code = readFileSync(join(HERE, source), "utf8");
    for (const fragment of config.full) assert.ok(!code.includes(fragment), `${source}: ${fragment}`);
  }
  // Markers and runners are quoted command fragments: the rule file must
  // not carry any of them as a string literal (`.test(` the method is not
  // the marker, so the check is on the quoted form).
  const code = readFileSync(join(HERE, "regla_suite_dev.js"), "utf8");
  for (const fragment of [...config.marcadores, ...config.runners])
    for (const quoted of [`"${fragment}"`, `'${fragment}'`])
      assert.ok(!code.includes(quoted), `regla_suite_dev.js: ${quoted}`);
});
