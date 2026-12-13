// MAPA-COMPACTACION: on its `context` hook (once per user turn) the
// adapter forwards a dev session's turn to `relay mapa-compactacion`
// and injects the returned section as a synthetic turn. PM sessions
// are never consulted here (the wake anchor carries their map). The
// core is a fake at the process boundary, like inbox.test.js.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { strict as assert } from "node:assert";
import test from "node:test";
import { crear } from "../inbox.js";

const HERE = dirname(new URL(import.meta.url).pathname);
void resolve(HERE, "..", "..", "..");

function scratch() {
  const base = mkdtempSync(join(tmpdir(), "mapa-compactacion-"));
  const repo = join(base, "repo");
  const gestion = join(base, "gestion");
  const inbox = join(gestion, "inbox");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  mkdirSync(inbox, { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "local.toml"), `gestion = "${gestion}"\n`);
  return { base, repo, gestion, inbox };
}

// Fake core: records argv and answers the mapa-compactacion consulta
// with a fixed section, like the real core after a compaction.
function fakeCore(dir) {
  const seen = join(dir, "llamadas.jsonl");
  const fake = join(dir, "fake-core.py");
  writeFileSync(
    fake,
    "import json,sys\n" +
      `open(${JSON.stringify(seen)}, "a").write(json.dumps(sys.argv[1:]) + "\\n")\n` +
      "if 'mapa-compactacion' in sys.argv:\n" +
      "    print('## Mapa de lo que ya cambiaste')\n" +
      "    print()\n" +
      "    print('MAPA a.rs b.rs')\n",
  );
  return { fake, seen };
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

async function withRelayPy(value, fn) {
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

const turnoUsuario = {
  messages: [{ role: "user", content: [{ type: "text", text: "sigue" }] }],
};

test("context hook forwards a dev turn and injects the mapa section once", async () => {
  const { base, repo } = scratch();
  const { fake, seen } = fakeCore(base);
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const plugin = crear(repo);
    const api = fakeApi(
      {
        "ses-dev": { parentID: "ses-padre", title: "dev-MAPA" },
        "ses-pm": { title: "PM-x" },
      },
      synthetics,
    );
    await plugin.setup(api);
    assert.equal(typeof api.hooks["context"], "function");

    await api.hooks["context"]({ sessionID: "ses-dev", ...turnoUsuario });
    assert.equal(synthetics.length, 1, JSON.stringify(synthetics));
    assert.equal(synthetics[0].sessionID, "ses-dev");
    assert.ok(synthetics[0].text.includes("## Mapa de lo que ya cambiaste"), synthetics[0].text);
    assert.ok(synthetics[0].text.includes("MAPA a.rs b.rs"), synthetics[0].text);
    const consultas = calls(seen).filter((a) => a.includes("mapa-compactacion"));
    assert.equal(consultas.length, 1, JSON.stringify(calls(seen)));
    assert.ok(consultas[0].includes("--sesion") && consultas[0].includes("ses-dev"));

    // PM sessions are not consulted on this hook: their map rides the wake.
    await api.hooks["context"]({ sessionID: "ses-pm", ...turnoUsuario });
    assert.equal(synthetics.length, 1, "PM sin inyección por el hook de contexto");
    assert.equal(
      calls(seen).filter((a) => a.includes("mapa-compactacion")).length,
      1,
      "el PM no se consulta en el context hook",
    );
  });
});

test("a failing core never blocks the turn", async () => {
  const { base, repo } = scratch();
  const fake = join(base, "fake-core-roto.py");
  writeFileSync(fake, "import sys\nsys.stderr.write('roto\\n')\nsys.exit(1)\n");
  const synthetics = [];
  await withRelayPy(fake, async () => {
    const plugin = crear(repo);
    const api = fakeApi({ "ses-dev": { parentID: "p", title: "dev" } }, synthetics);
    await plugin.setup(api);
    await api.hooks["context"]({ sessionID: "ses-dev", ...turnoUsuario });
    assert.equal(synthetics.length, 0);
  });
  // The exec boundary itself is exercised by the scratch run above via
  // the fake; keep the import used so lint stays quiet in editors.
  void execFileSync;
});
