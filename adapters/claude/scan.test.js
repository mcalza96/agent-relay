// ESCANEO-ACOTADO: the Claude PreToolUse hook blocks a dev walk rooted
// outside the worktree with the nucleus reason; narrow roots and non-dev
// checkouts pass.
import { existsSync, mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import assert from "node:assert/strict";
import { procesar } from "./hook.js";

const HERE = dirname(new URL(import.meta.url).pathname);
const REPO = resolve(HERE, "..", "..");
const RELAY_BIN =
  process.env.RELAY_TEST_BIN || join(REPO, "target", "debug", "relay");

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "scan-claude-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  return { base, repo };
}

// A fake core at the process boundary: the shim execs the compiled relay,
// so the hook reaches the real nucleus verdict.
function realCoreShim(dir) {
  const fake = join(dir, "shim-core.py");
  writeFileSync(
    fake,
    "import os,sys\n" +
      `os.execv(${JSON.stringify(RELAY_BIN)}, [${JSON.stringify(RELAY_BIN)}, *sys.argv[1:]])\n`,
  );
  return fake;
}

const bash = (repo, command) => ({
  tool_name: "Bash",
  tool_input: { command },
  cwd: repo,
  session_id: "s",
});

function withRelayPy(value, fn) {
  const old = process.env.RELAY_PY;
  process.env.RELAY_PY = value;
  try {
    return fn();
  } finally {
    if (old === undefined) delete process.env.RELAY_PY;
    else process.env.RELAY_PY = old;
  }
}

test("a dev walk outside the worktree is blocked with the bounded root", () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base, repo } = scratchDev();
  withRelayPy(realCoreShim(base), () => {
    assert.throws(
      () => procesar(bash(repo, "find / -name *.crate -path *go*")),
      (err) =>
        err.message.startsWith("bloqueado: unbounded-scan") &&
        err.message.includes("~/.cargo/registry"),
    );
  });
});

test("narrow roots pass the hook", () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base, repo } = scratchDev();
  withRelayPy(realCoreShim(base), () => {
    assert.equal(procesar(bash(repo, "grep -r x src")), null);
  });
});

test("outside a dev worktree even a root walk passes", () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base } = scratchDev();
  const plain = mkdtempSync(join(tmpdir(), "scan-claude-plain-"));
  withRelayPy(realCoreShim(base), () => {
    assert.doesNotThrow(() => procesar(bash(plain, "find / -name x")));
  });
});
