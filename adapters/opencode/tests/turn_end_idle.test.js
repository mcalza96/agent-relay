// TURN-END-OPENCODE: the idle turn-end push of a PM.
//
// On `experimental.idle` with no harness background work, the plugin sends
// the session's last assistant message to `relay turn-end` via stdin
// `{last_assistant_message, stop_hook_active}` and, on `decision: block`,
// injects `reason` as a synthetic message so the turn continues. One push
// per turn; turn-end runs before the compromiso push. These tests drive the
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
      "if not active and ('ahora hago' in text or 'ahora reviso' in text or 'lanzo ' in text):\n" +
      "  print(json.dumps({'decision': 'block', 'reason': 'turn-end: keep going'}))\n",
  );
  return { fake, seen };
}

function fakeApi(sessions, messagesBySession, synthetics, prompts = null, inject = "synthetic") {
  const hooks = {};
  const session = {
    async hook(name, fn) {
      hooks[name] = fn;
    },
    async get({ sessionID }) {
      return sessions[sessionID];
    },
    // Like the real v2 SDK (opencode 2.3.1): the transcript comes from
    // `session.context`, and `get` returns the info without messages.
    async context({ sessionID }) {
      return messagesBySession[sessionID] ?? [];
    },
    async messages({ sessionID }) {
      return messagesBySession[sessionID] ?? [];
    },
  };
  if (inject === "synthetic" || inject === "both") {
    session.synthetic = async ({ sessionID, text }) => {
      synthetics.push({ sessionID, text });
    };
  }
  if ((inject === "prompt" || inject === "both") && prompts) {
    session.prompt = async ({ sessionID, text }) => {
      prompts.push({ sessionID, text });
    };
  }
  return { hooks, session };
}

async function idleHook(project, sessions, messagesBySession, synthetics, prompts = null, inject = "synthetic") {
  const plugin = crear(project);
  const api = fakeApi(sessions, messagesBySession, synthetics, prompts, inject);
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

function compromisoCalls(seen) {
  return calls(seen).filter((c) => (c.argv || []).includes("compromiso"));
}

// TURN-END-OPENCODE-VIVO: one line per push and per idle-no-push in
// `<inbox>/.turn-end.log` (`date sid "turn-end" event [extra]`).
function turnEndLog(inbox) {
  const log = join(inbox, ".turn-end.log");
  if (!existsSync(log)) return [];
  return readFileSync(log, "utf8")
    .split("\n")
    .filter(Boolean);
}

const PROMISE = [{ role: "assistant", content: [{ type: "text", text: "Listo el commit.\n\nAhora hago la PR." }] }];

test("promise with no background makes one turn-end push before the compromiso push", async () => {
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
  assert.deepEqual(compromisoCalls(seen), [], "turn-end blocked: the compromiso push waits");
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

// TURN-END-OPENCODE-VIVO: both example closings push, one test each.
test("'Ahora reviso la PR y luego la firmo.' pushes", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  const closing = [
    { role: "assistant", content: [{ type: "text", text: "Ahora reviso la PR y luego la firmo." }] },
  ];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: closing }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.equal(turnEndCalls(seen).length, 1);
  assert.equal(synthetics.length, 1);
  assert.match(synthetics[0].text, /turn-end/);
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1, "one line per push");
  assert.match(lineas[0], /ses1 "turn-end" push injected:synthetic/);
});

test("'Ahora hago el merge.' pushes", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  const closing = [
    { role: "assistant", content: [{ type: "text", text: "Ahora hago el merge." }] },
  ];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: closing }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.equal(turnEndCalls(seen).length, 1);
  assert.equal(synthetics.length, 1);
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1, "one line per push");
  assert.match(lineas[0], /ses1 "turn-end" push injected:synthetic/);
});

test("every idle outcome leaves exactly one measurement line", async () => {
  const { base, repo, inbox } = scratch();
  const { fake } = recordTurnEnd(base);
  const REPORT = [{ role: "assistant", content: [{ type: "text", text: "Hecho: PR mergeada." }] }];
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: REPORT }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [{ kind: "x" }] });
  });
  assert.deepEqual(synthetics, [], "a plain report never pushes");
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 2, "one line per idle run, no spam");
  assert.match(lineas[0], /ses1 "turn-end" idle-no-push no-promise/);
  assert.match(lineas[1], /ses1 "turn-end" idle-no-push background/);
});

test("the retry and the empty cases log why idle did not push", async () => {
  const { base, repo, inbox } = scratch();
  const { fake } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 2);
  assert.match(lineas[0], /push injected:synthetic/);
  assert.match(lineas[1], /idle-no-push already-pushed/);
});

test("no last message and dev sessions log their own idle-no-push reason", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(
      repo,
      { ses1: { title: "PM-x" }, "ses-dev": { parentID: "p", title: "PM-x" }, ses2: {} },
      { ses1: [], "ses-dev": PROMISE },
      synthetics,
    );
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    await hooks["experimental.idle"]({ sessionID: "ses-dev", background: [] });
    await hooks["experimental.idle"]({ sessionID: "ses2", background: [] });
  });
  assert.deepEqual(turnEndCalls(seen), [], "nothing to consult without a message");
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 3);
  assert.match(lineas[0], /ses1 "turn-end" idle-no-push no-message/);
  assert.match(lineas[1], /ses-dev "turn-end" idle-no-push dev/);
  assert.match(lineas[2], /ses2 "turn-end" idle-no-push no-title/);
});

test("prompt fallback and missing inject both log the via", async () => {
  const { base, repo, inbox } = scratch();
  const { fake } = recordTurnEnd(base);
  const prompts = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(
      repo,
      { ses1: { title: "PM-x" }, ses2: { title: "PM-x" } },
      { ses1: PROMISE, ses2: PROMISE },
      [],
      prompts,
      "prompt",
    );
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.equal(prompts.length, 1);
  let lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /ses1 "turn-end" push injected:prompt/);

  const none = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(
      repo,
      { ses1: { title: "PM-x" } },
      { ses1: PROMISE },
      none,
      null,
      "none",
    );
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.deepEqual(none, [], "no inject available");
  lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 2, "the failed push still leaves its line");
  assert.match(lineas[1], /ses1 "turn-end" push injected:failed/);
});

// TURN-END-OPENCODE-VIVO: the live `session.context` shape of opencode 2.3.1
// (`{type: "user", text}`, `{type: "assistant", content: [...]}` with
// reasoning parts). The plugin reads the transcript with `session.context`
// because `session.messages` does not exist and `session.get` returns the
// info without messages; reasoning parts never count as the closing.
test("the live context shape yields the closing without reasoning", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  const live = [
    { id: "m1", type: "user", text: "haz algo", files: [] },
    {
      id: "m2",
      type: "assistant",
      agent: "build",
      content: [
        { type: "reasoning", text: "Ahora hago trampa en el razonamiento." },
        { type: "text", text: "Ahora reviso la PR y luego la firmo." },
      ],
    },
  ];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: live }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  const hechas = turnEndCalls(seen);
  assert.equal(hechas.length, 1, "context feeds the core");
  assert.equal(
    hechas[0].stdin.last_assistant_message,
    "Ahora reviso la PR y luego la firmo.",
    "reasoning stays out of the closing",
  );
  assert.equal(synthetics.length, 1);
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /ses1 "turn-end" push injected:synthetic/);
});

test("without context the legacy messages shape still feeds the core", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordTurnEnd(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const plugin = crear(repo);
    const api = fakeApi({ ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    delete api.session.context;
    await plugin.setup(api);
    await api.hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.equal(turnEndCalls(seen).length, 1);
  assert.equal(synthetics.length, 1);
  assert.equal(turnEndLog(inbox).length, 1);
});

test("an unreadable core answer logs core-error and falls back to the compromiso read", async () => {
  const { base, repo, inbox } = scratch();
  const rota = join(base, "fake-roto.py");
  writeFileSync(rota, "import sys; sys.stderr.write('core down\n'); sys.exit(1)\n");
  const synthetics = [];
  await withRelayPy(rota, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.deepEqual(synthetics, [], "no push without a core decision");
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /ses1 "turn-end" idle-no-push core-error/);
});

// COMPROMISO-C2: the idle consult carries the session mailbox and the
// inbox root (`--to`, `--inbox`); a block reason is injected as-is.
test("turn-end argv carries --to and --inbox, and a block push injects its reason", async () => {
  const { base, repo, inbox } = scratch();
  const seen = join(base, "llamadas.jsonl");
  const fake = join(base, "fake-block.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      `SEEN = ${JSON.stringify(seen)}\n` +
      "raw = sys.stdin.read()\n" +
      "open(SEEN, 'a').write(json.dumps({'argv': sys.argv[1:], 'stdin': json.loads(raw)}) + '\\n')\n" +
      "print(json.dumps({'decision': 'block', 'reason': 'turn-end: PM-x has an open commitment'}))\n",
  );
  const REPORT = [{ role: "assistant", content: [{ type: "text", text: "Hecho: PR mergeada." }] }];
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: REPORT }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  const hechas = turnEndCalls(seen);
  assert.equal(hechas.length, 1);
  const argv = hechas[0].argv;
  assert.ok(argv.includes("turn-end"), JSON.stringify(argv));
  assert.ok(argv.includes("--to") && argv.includes("PM-x"), JSON.stringify(argv));
  const at = argv.indexOf("--inbox");
  assert.notEqual(at, -1, JSON.stringify(argv));
  assert.equal(argv[at + 1], inbox);
  assert.equal(synthetics.length, 1, "a block push keeps the turn");
  assert.match(synthetics[0].text, /open commitment/);
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /ses1 "turn-end" push injected:synthetic/);
});

// A systemMessage answer closes the turn (no inject) and logs why.
test("a systemMessage closes the turn and logs tope", async () => {
  const { base, repo, inbox } = scratch();
  const fake = join(base, "fake-tope.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      "sys.stdin.read()\n" +
      "if 'compromiso' not in sys.argv:\n" +
      "  print(json.dumps({'systemMessage': 'turn-end: PM-x stopped'}))\n",
  );
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const hooks = await idleHook(repo, { ses1: { title: "PM-x" } }, { ses1: PROMISE }, synthetics);
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
  });
  assert.deepEqual(synthetics, [], "the systemMessage lets the turn close");
  const lineas = turnEndLog(inbox);
  assert.equal(lineas.length, 1);
  assert.match(lineas[0], /ses1 "turn-end" idle-no-push tope/);
});
