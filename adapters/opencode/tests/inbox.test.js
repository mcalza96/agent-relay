// COMPROMISO-C2: the end-of-turn compromiso push of an idle PM.
//
// The SDK idle hook is `experimental.idle` on `session.hook` with payload
// `{sessionID, background}` (`background` is the list of running background
// items; the opencode binary fires
// `trigger("session", "experimental.idle", {sessionID, background})` and its
// own goal plugin reads `L.sessionID` / `L.background` with `.some` on it).
// These tests drive the registered hook with that shape against a scratch
// inbox, never the real registry.
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import { crear } from "../inbox.js";

const HERE = dirname(new URL(import.meta.url).pathname);
const REPO = resolve(HERE, "..", "..", "..");
const RELAY_BIN =
  process.env.RELAY_TEST_BIN || join(REPO, "target", "debug", "relay");

function scratch() {
  const base = mkdtempSync(join(tmpdir(), "mandato-empuje-"));
  const repo = join(base, "repo");
  const gestion = join(base, "gestion");
  const inbox = join(gestion, "inbox");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  mkdirSync(inbox, { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "local.toml"), `gestion = "${gestion}"\n`);
  return { base, repo, gestion, inbox };
}

// A fake core at the process boundary: records the argv it was called with
// and answers like `relay compromiso mios`. Written to tmp at runtime, never
// committed (Neto Python <= 0).
function recordCore(dir) {
  const seen = join(dir, "llamadas.jsonl");
  const fake = join(dir, "fake-core.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      `open(${JSON.stringify(seen)}, "a").write(json.dumps(sys.argv[1:]) + "\\n")\n` +
      'print(\'{"nudge": "recorded"}\')\n',
  );
  return { fake, seen };
}

function failingCore(dir, reason) {
  const fake = join(dir, "fail-core.py");
  writeFileSync(
    fake,
    "import sys\nsys.stderr.write(" + JSON.stringify(reason + "\n") + ")\nsys.exit(1)\n",
  );
  return fake;
}

// The real core behind a python shim, so the plugin's `["python3", RELAY_PY,
// ...]` invocation reaches the compiled relay. The shim lives in tmp.
function realCore(dir) {
  const fake = join(dir, "shim-core.py");
  writeFileSync(
    fake,
    "import os,sys\n" + `os.execv(${JSON.stringify(RELAY_BIN)}, [${JSON.stringify(RELAY_BIN)}, *sys.argv[1:]])\n`,
  );
  return fake;
}

function fakeApi(sessions, synthetics = []) {
  const hooks = {};
  return {
    hooks,
    session: {
      async hook(name, fn) {
        hooks[name] = fn;
      },
      async get({ sessionID }) {
        return sessions[sessionID];
      },
      async synthetic({ sessionID, text }) {
        synthetics.push({ sessionID, text });
      },
    },
  };
}

async function idleHook(project, sessions) {
  const plugin = crear(project);
  const api = fakeApi(sessions);
  await plugin.setup(api);
  return api.hooks;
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

function calls(seen) {
  if (!existsSync(seen)) return [];
  return readFileSync(seen, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));
}

function relay(bin, args) {
  return execFileSync(bin, args, { encoding: "utf8", timeout: 60000 }).trim();
}

test("idle hook is experimental.idle with the SDK shape: [] wakes, items wait", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordCore(base);
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } });
    // Pinned to the SDK: `session.hook("experimental.idle", ...)` is the name
    // the opencode binary itself uses; the event-stream name `session.idle`
    // registered here would never fire.
    assert.equal(typeof hooks["experimental.idle"], "function");
    assert.equal(hooks["session.idle"], undefined);

    // The SDK fires `{sessionID, background}` with `background` a list. The
    // old `if (req?.background)` treated `[]` as truthy and never nudged.
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    let hechas = calls(seen);
    assert.equal(hechas.length, 2);
    // DESPERTAR-EN-BORDE: the edge runs first, before the commitment push.
    assert.ok(hechas[0].includes("borde"));
    assert.ok(hechas[0].includes("--sesion") && hechas[0].includes("ses1"));
    assert.ok(hechas[0].includes("--estado") && hechas[0].includes("idle"));
    assert.equal(hechas[1][0], "compromiso");
    assert.ok(hechas[1].includes("mios"));
    assert.ok(hechas[1].includes("PM-x"));

    // Real background work still waits: no send attempt.
    await hooks["experimental.idle"]({
      sessionID: "ses1",
      background: [{ kind: "subagent", sessionID: "ses1" }],
    });
    assert.equal(calls(seen).length, 2);
  });
});

test("a mandate-opened commitment pushes on idle and survives the mandate close", async () => {
  assert.ok(existsSync(RELAY_BIN), `build the core first: cargo build -p relay-cli (${RELAY_BIN})`);
  const { base, repo, gestion, inbox } = scratch();
  mkdirSync(join(gestion, "epic-test"), { recursive: true });
  // The core only takes a folder that is already a mailbox.
  mkdirSync(join(inbox, ".relay"), { recursive: true });
  appendFileSync(
    join(gestion, "epic-test", "STATUS.md"),
    "| Ticket | PM | x | Estado |\n| T-1 algo | PM-x | x | pending |\n",
  );
  relay(RELAY_BIN, ["mandate", "open", "--inbox", inbox, "--by", "owner", "--to", "PM-x",
    "--words", "sigue", "--epic", "epic-test", "--ticket", "T-1"]);
  const abiertos = JSON.parse(relay(RELAY_BIN, ["mandate", "show", "--inbox", inbox, "--to", "PM-x"]));
  assert.equal(abiertos.length, 1);
  const id = abiertos[0].id;
  assert.match(String(id), /^MD-/);

  const synthetics = [];
  await withRelayPy(realCore(base), async () => {
    const plugin = crear(repo);
    const api = fakeApi({ "ses-pm": { title: "PM-x" } }, synthetics);
    await plugin.setup(api);
    await api.hooks["experimental.idle"]({ sessionID: "ses-pm", background: [] });
  });
  assert.equal(synthetics.length, 1, "the idle PM gets its open commitment injected");
  assert.match(synthetics[0].text, /ticket:T-1/);
  assert.match(synthetics[0].text, /quiet-since/);

  relay(RELAY_BIN, ["mandate", "close", id, "--inbox", inbox, "--reason", "done", "--by", "owner"]);
  assert.deepEqual(JSON.parse(relay(RELAY_BIN, ["mandate", "show", "--inbox", inbox, "--to", "PM-x"])), []);

  // EMPUJE-UNICO: the same line is pushed once per window, so an idle right
  // after the first push injects nothing.
  const repetido = [];
  await withRelayPy(realCore(base), async () => {
    const plugin = crear(repo);
    const api = fakeApi({ "ses-pm": { title: "PM-x" } }, repetido);
    await plugin.setup(api);
    await api.hooks["experimental.idle"]({ sessionID: "ses-pm", background: [] });
  });
  assert.equal(repetido.length, 0, "the same line inside the window is not pushed again");
  // The window elapses (its memory is gone).
  rmSync(join(inbox, ".relay", "sondeo"), { recursive: true, force: true });

  // The mandate is closed, but the ticket debt it ensured is still owed:
  // only the ticket outcome closes it, so the push repeats.
  const despues = [];
  await withRelayPy(realCore(base), async () => {
    const plugin = crear(repo);
    const api = fakeApi({ "ses-pm": { title: "PM-x" } }, despues);
    await plugin.setup(api);
    await api.hooks["experimental.idle"]({ sessionID: "ses-pm", background: [] });
  });
  assert.equal(despues.length, 1, "closed mandate: the ticket commitment still pushes");
  assert.match(despues[0].text, /ticket:T-1/);
});

test("failed send leaves one line with the reason; the turn is never blocked", async () => {
  const { repo, inbox } = scratch();
  await withRelayPy(failingCore(repo, "boom: core down"), async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } });
    // Must not throw: the turn is never blocked.
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  const log = join(inbox, ".nudge.log");
  assert.ok(existsSync(log), "one line in the consumer log");
  const lineas = readFileSync(log, "utf8").split("\n").filter(Boolean);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /boom: core down/);
  assert.match(lineas[0], /compromiso mios/);
});

test("a one-shot dev session never nudges: no message, no send attempt", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordCore(base);
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { "ses-dev": { parentID: "ses-padre", title: "PM-x" } });
    await hooks["experimental.idle"]({ sessionID: "ses-dev", background: [] });
  });
  assert.deepEqual(calls(seen), [], "the compromiso read never runs for a session with parentID");
  assert.ok(!existsSync(join(inbox, ".nudge.log")), "no send, no failure line either");
});
