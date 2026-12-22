// ESCANEO-ACOTADO: the opencode guard blocks a dev walk rooted outside the
// worktree with the nucleus reason; narrow roots and non-dev checkouts pass.
import { existsSync, mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import { crear } from "../guard.js";

const HERE = dirname(new URL(import.meta.url).pathname);
const REPO = resolve(HERE, "..", "..", "..");
const RELAY_BIN =
  process.env.RELAY_TEST_BIN || join(REPO, "target", "debug", "relay");

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "scan-opencode-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "relay-dev.json"), JSON.stringify({ id: "T-1" }));
  return { base, repo };
}

// A fake core at the process boundary: the shim execs the compiled relay,
// so the guard reaches the real nucleus verdict.
function realCoreShim(dir) {
  const fake = join(dir, "shim-core.py");
  writeFileSync(
    fake,
    "import os,sys\n" +
      `os.execv(${JSON.stringify(RELAY_BIN)}, [${JSON.stringify(RELAY_BIN)}, *sys.argv[1:]])\n`,
  );
  return fake;
}

async function beforeHook(project) {
  const plugin = crear(project);
  const hooks = {};
  await plugin.setup({
    location: { directory: project },
    tool: {
      hook: async (name, fn) => {
        hooks[name] = fn;
      },
    },
  });
  return hooks["execute.before"];
}

function withRelayPy(value, fn) {
  const old = process.env.RELAY_PY;
  process.env.RELAY_PY = value;
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      if (old === undefined) delete process.env.RELAY_PY;
      else process.env.RELAY_PY = old;
    });
}

const shell = (command) => ({ tool: "shell", sessionID: "s", input: { command } });

test("a dev walk outside the worktree is blocked with the bounded root", async () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base, repo } = scratchDev();
  await withRelayPy(realCoreShim(base), async () => {
    const before = await beforeHook(repo);
    await assert.rejects(
      before(shell("find / -name *.crate -path *go*")),
      (err) =>
        err.message.startsWith("bloqueado: unbounded-scan") &&
        err.message.includes("~/.cargo/registry"),
    );
  });
});

test("narrow roots pass the guard", async () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base, repo } = scratchDev();
  await withRelayPy(realCoreShim(base), async () => {
    const before = await beforeHook(repo);
    await before(shell("grep -r x src"));
    await before(shell("find crates -name x"));
  });
});

test("outside a dev worktree even a root walk passes", async () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base } = scratchDev();
  const plain = mkdtempSync(join(tmpdir(), "scan-opencode-plain-"));
  await withRelayPy(realCoreShim(base), async () => {
    const before = await beforeHook(plain);
    await before(shell("find / -name x"));
  });
});
