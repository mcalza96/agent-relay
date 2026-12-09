// TURN-END-OPENCODE: the idle turn-end push of a PM.
//
// On `experimental.idle` with no harness background work, the plugin sends
// the session's last assistant message to `relay turn-end` via stdin
// `{last_assistant_message, stop_hook_active}` and, on `decision: block`,
// injects `reason` as a synthetic message so the turn continues. One push
// per turn; turn-end runs before the mandate nudge. These tests drive the
// registered hook with a fake `api.session` against a scratch inbox, never
// the real registry.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import { crear } from "../inbox.js";

const HERE = dirname(new URL(import.meta.url).pathname);
const REPO = resolve(HERE, "..", "..", "..");

function scratch() {
  const base = mkdtempSync(join(tmpdir(), "turn-end-idle-"));
  const repo = join(base, "repo");
  const gestion = join(base, "gestion");
  const inbox = join(gestion, "inbox");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  mkdirSync(inbox, { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "local.toml"), `gestion = "${gestion}"\n`);
  return { base, repo, gestion, inbox };
}

// A fake core at the process boundary: records argv plus the stdin JSON it
// was given, then answers like `relay turn-end`. A promise with no retry
// blocks; anything else (a retry, or no promise wording) lets the turn close.
// Written to tmp at runtime, never committed (Neto Python <= 0).
function recordTurnEnd(dir) {
  const seen = join(dir, "llamadas.jsonl");
  const fake = join(dir, "fake-turn-end.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      `SEEN = ${JSON.stringify(seen)}\n` +
      "raw = sys.stdin.read()\n" +
      "try:\n" +
      "  body = json.loads(raw) if raw.strip() else {}\n" +
      "except Exception:\n" +
      "  body = {}\n" +
      "open(SEEN, 'a').write(json.dumps({'argv': sys.argv[1:], 'stdin': body}) + '\\n')\n" +
      "text = str((body.get('last_assistant_message') or '')).lower()\n" +
      "active = body.get('stop_hook_active') is True\n" +
      "if not active and ('ahora hago' in text or 'lanzo ' in text):\n" +
      "  print(json.dumps({'decision': 'block', 'reason': 'turn-end: keep going'}))\n",
  );
  return { fake, seen };
}

function fakeApi(sessions, messagesBySession, synthetics) {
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
      async messages({ sessionID }) {
        return messagesBySession[sessionID] ?? [];
      },
      async synthetic({ sessionID, text }) {
        synthetics.push({ sessionID, text });
      },
    },
  };
}

async function idleHook(project, sessions, messagesBySession, synthetics) {
  const plugin = crear(project);
  const api = fakeApi(sessions, messagesBySession, synthetics);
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

function turnEndCalls(seen) {
  return calls(seen).filter((c) => (c.argv || []).includes("turn-end"));
}

function mandateCalls(seen) {
  return calls(seen).filter((c) => (c.argv || []).includes("mandate"));
}

const PROMISE = [{ role: "assistant", content: [{ type: "text", text: "Listo el commit.\n\nAhora hago la PR." }] }];

test("promise with no background makes one turn-end push before the nudge", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  const hechas = turnEndCalls(seen);
  assert.equal(hechas.length, 1);
  assert.equal(hechas[0].stdin.stop_hook_active, false);
  assert.match(String(hechas[0].stdin.last_assistant_message), /Ahora hago/);
  assert.equal(synthetics.length, 1);
  assert.equal(synthetics[0].sessionID, "ses1");
  assert.match(synthetics[0].text, /turn-end/);
  assert.deepEqual(mandateCalls(seen), [], "turn-end blocked: the mandate nudge waits");
});

test("harness background work means no turn-end call at all", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({
      sessionID: "ses1",
      background: [{ kind: "subagent", sessionID: "ses1" }],
    });
  });
  assert.deepEqual(turnEndCalls(seen), []);
  assert.deepEqual(synthetics, []);
});

test("the second idle of the same turn never pushes twice", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.equal(synthetics.length, 1, "one push per turn");
  const hechas = turnEndCalls(seen);
  assert.equal(hechas.length, 2, "the retry still consults the core");
  assert.equal(hechas[0].stdin.stop_hook_active, false);
  assert.equal(hechas[1].stdin.stop_hook_active, true);
});

test("a one-shot dev session never calls turn-end", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(
      repo,
      { "ses-dev": { parentID: "ses-padre", title: "PM-x" } },
      { "ses-dev": PROMISE },
      synthetics,
    );
    await hooks["experimental.idle"]({ sessionID: "ses-dev", background: [] });
  });
  assert.deepEqual(turnEndCalls(seen), []);
  assert.deepEqual(synthetics, []);
});
