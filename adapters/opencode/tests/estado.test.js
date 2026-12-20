// ESTADO-POR-HOOKS-OPENCODE: the opencode plugin reports the agent's own
// state through `relay borde`, the one channel, on the SDK's session events
// (`session.status` carries `{sessionID, status: {type}}`, `session.idle`
// `{sessionID}`, `session.error` `{sessionID, error}`), and does nothing
// outside a relay launch. These tests drive the registered hooks with that
// shape against a scratch inbox and a fake core at the process boundary.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import { crear, estadoDeStatus } from "../estado.js";

function scratch() {
  const base = mkdtempSync(join(tmpdir(), "estado-opencode-"));
  const repo = join(base, "repo");
  const gestion = join(base, "gestion");
  const inbox = join(gestion, "inbox");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  mkdirSync(inbox, { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "local.toml"), `gestion = "${gestion}"\n`);
  return { base, repo, inbox };
}

// A fake core at the process boundary: records the argv it was called with.
function recordCore(dir) {
  const seen = join(dir, "llamadas.jsonl");
  const fake = join(dir, "fake-core.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      `open(${JSON.stringify(seen)}, "a").write(json.dumps(sys.argv[1:]) + "\\n")\n`,
  );
  return { fake, seen };
}

function fakeApi() {
  const hooks = {};
  return {
    hooks,
    session: {
      async hook(name, fn) {
        hooks[name] = fn;
      },
    },
  };
}

function calls(seen) {
  if (!existsSync(seen)) return [];
  return readFileSync(seen, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
}

// Runs `fn` with the given environment, as the launcher would set it, and
// restores it after.
async function conEntorno(valores, fn) {
  const previos = {};
  for (const [k, v] of Object.entries(valores)) {
    previos[k] = process.env[k];
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
  try {
    return await fn();
  } finally {
    for (const [k, v] of Object.entries(previos)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  }
}

test("el status del SDK se traduce a working|idle", () => {
  assert.equal(estadoDeStatus({ type: "busy" }), "working");
  assert.equal(estadoDeStatus({ type: "retry", attempt: 1 }), "working");
  assert.equal(estadoDeStatus({ type: "idle" }), "idle");
  assert.equal(estadoDeStatus("busy"), "working");
  assert.equal(estadoDeStatus({ type: "raro" }), null);
  assert.equal(estadoDeStatus(undefined), null);
});

test("el evento de estado llama a borde con la sesión, el estado y el pid del CLI", async () => {
  const { base, repo, inbox } = scratch();
  const { fake, seen } = recordCore(base);
  await conEntorno({ RELAY_PY: fake, AGENT_RELAY_AGENTE: "tok-1" }, async () => {
    const api = fakeApi();
    await crear(repo).setup(api);
    const hooks = api.hooks;

    await hooks.status({ sessionID: "ses1", status: { type: "busy" } });
    await hooks.status({ sessionID: "ses1", status: { type: "busy" } }); // same state: no repeat
    await hooks.status({ sessionID: "ses1", status: { type: "idle" } });
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] }); // already idle
    await hooks.error({ sessionID: "ses1", error: { message: "boom" } }); // already idle

    const hechas = calls(seen);
    assert.equal(hechas.length, 2, JSON.stringify(hechas));
    assert.deepEqual(hechas[0], [
      "borde", inbox, "--sesion", "ses1", "--estado", "working", "--pid", String(process.pid),
    ]);
    assert.deepEqual(hechas[1], [
      "borde", inbox, "--sesion", "ses1", "--estado", "idle", "--pid", String(process.pid),
    ]);
  });
});

test("sin AGENT_RELAY_AGENTE el plugin no reporta nada", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = recordCore(base);
  await conEntorno({ RELAY_PY: fake, AGENT_RELAY_AGENTE: undefined }, async () => {
    const api = fakeApi();
    await crear(repo).setup(api);
    const hooks = api.hooks;

    await hooks.status({ sessionID: "ses1", status: { type: "busy" } });
    await hooks["experimental.idle"]({ sessionID: "ses1", background: [] });
    await hooks.error({ sessionID: "ses1", error: { message: "boom" } });

    assert.deepEqual(calls(seen), []);
  });
});
