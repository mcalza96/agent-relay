// MAPA-EXPLORACION: el adapter solo reenvía — adjunta el texto que
// devuelve `relay mapa racha`, no bloquea nunca, y solo corre en devs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { adjuntarMapa, aplicarMapaAResultado, clasificarLectura, identificadorDePatron } from "./shell_guard.js";

function worktreeDev() {
  const dir = mkdtempSync(join(tmpdir(), "mapa-racha-"));
  const gitdir = join(dir, "gitdir-real");
  mkdirSync(gitdir);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ ticket: "MAPA-EXPLORACION" }));
  writeFileSync(join(dir, ".git"), `gitdir: ${gitdir}\n`);
  return dir;
}

test("attaches the text relay returns to the tool result without blocking", () => {
  const wt = worktreeDev();
  const llamadas = [];
  const event = {
    tool: "read", sessionID: "ses-1",
    input: { filePath: join(wt, "src/a.rs") },
    result: { content: [{ type: "text", text: "contenido previo" }] },
  };
  adjuntarMapa(event, wt, (args) => { llamadas.push(args); return "MAPA-XYZ\n"; });
  assert.deepEqual(llamadas, [[
    "mapa", "racha", "ses-1", "--herramienta", "read",
    "--objetivo", join(wt, "src/a.rs"),
  ]]);
  assert.deepEqual(event.result.content, [
    { type: "text", text: "contenido previo" },
    { type: "text", text: "mapa de lo que estás buscando: MAPA-XYZ" },
  ]);
  assert.equal(event.mapaContexto, undefined);
});

test("without a result yet it stashes the note for execute.after", () => {
  const wt = worktreeDev();
  const event = { tool: "grep", sessionID: "ses-2", input: { pattern: "acotarLectura" } };
  adjuntarMapa(event, wt, () => "MAPA-GREP");
  assert.equal(event.mapaContexto, "mapa de lo que estás buscando: MAPA-GREP");
  event.result = { content: [{ type: "text", text: "hits" }] };
  aplicarMapaAResultado(event);
  assert.equal(event.result.content.length, 2);
  assert.equal(event.result.content[1].text, "mapa de lo que estás buscando: MAPA-GREP");
  assert.equal(event.mapaContexto, undefined);
});

test("an edit is forwarded as the reset, a non-reading shell is not counted", () => {
  const wt = worktreeDev();
  const llamadas = [];
  const correr = (args) => { llamadas.push(args); return ""; };
  adjuntarMapa({ tool: "edit", sessionID: "s", input: { filePath: "a.rs" } }, wt, correr);
  adjuntarMapa({ tool: "shell", sessionID: "s", input: { command: "cargo test --workspace" } }, wt, correr);
  adjuntarMapa({ tool: "shell", sessionID: "s", input: { command: "cat a.rs" } }, wt, correr);
  assert.deepEqual(llamadas.map((a) => a[a.indexOf("--herramienta") + 1]), ["edit", "shell-lectura"]);
});

test("a failing relay and a non-dev session never throw nor attach", () => {
  const wt = worktreeDev();
  const event = { tool: "read", sessionID: "s", input: { filePath: "a.rs" }, result: { content: [] } };
  adjuntarMapa(event, wt, () => { throw new Error("sin relay"); });
  assert.deepEqual(event.result.content, []);
  let llamadas = 0;
  const plano = mkdtempSync(join(tmpdir(), "mapa-plano-"));
  adjuntarMapa(event, plano, () => { llamadas++; return "MAPA"; });
  assert.equal(llamadas, 0);
  assert.deepEqual(event.result.content, []);
});

// CODEGRAPH-AL-BUSCAR: solo la búsqueda recursiva de UN identificador pide
// el índice; una regex o un grep de un archivo siguen siendo lectura común.
test("only a recursive identifier search carries the symbol", () => {
  assert.equal(identificadorDePatron("acotarLectura"), "acotarLectura");
  assert.equal(identificadorDePatron("\\bRacha\\b"), "Racha");
  assert.equal(identificadorDePatron("^run$"), "run");
  assert.equal(identificadorDePatron("foo.*"), null);
  assert.equal(identificadorDePatron("foo|bar"), null);
  assert.equal(identificadorDePatron("[a-z]+"), null);
  assert.equal(identificadorDePatron(""), null);

  const grep = (command) => clasificarLectura({ tool: "shell", input: { command } });
  assert.equal(grep("rg -n acotarLectura crates").simbolo, "acotarLectura");
  assert.equal(grep("grep -rn 'acotarLectura' crates").simbolo, "acotarLectura");
  assert.equal(grep("grep -R --include='*.rs' acotarLectura .").simbolo, "acotarLectura");
  assert.equal(grep("rg --type rust acotarLectura").simbolo, "acotarLectura");
  assert.equal(grep("rg -e acotarLectura crates").simbolo, "acotarLectura");
  assert.equal(grep("grep -n acotarLectura crates/relay-core/src/lectura_acotada.rs").simbolo, undefined);
  assert.equal(grep("grep -rn 'acotar.*' crates").simbolo, undefined);
  assert.equal(grep("cat acotarLectura.txt").simbolo, undefined);
  assert.equal(
    clasificarLectura({ tool: "grep", input: { pattern: "Racha", path: "crates" } }).simbolo,
    "Racha",
  );
  assert.equal(
    clasificarLectura({ tool: "grep", input: { pattern: "Racha.*", path: "crates" } }).simbolo,
    null,
  );
});

// CODEGRAPH-SIN-INDICE: the whole command counts, not only its first
// segment: `cd … && rg`, pipes and loops carry the symbol too.
test("every shell segment is classified, not only the first", () => {
  const grep = (command) => clasificarLectura({ tool: "shell", input: { command } });
  for (const command of [
    "cd crates/relay-engine && rg -n acotarLectura",
    "rg acotarLectura | head -5",
    "for f in *.rs; do grep -rn acotarLectura \"$f\"; done",
    "cd . && cat a.rs | grep -rn 'acotarLectura' crates",
    "FOO=1 do rg acotarLectura .",
  ]) {
    assert.equal(grep(command)?.herramienta, "shell-lectura", command);
    assert.equal(grep(command)?.simbolo, "acotarLectura", command);
  }
  assert.equal(grep("cd crates && cargo test --workspace"), null);
  assert.equal(grep("git grep acotarLectura | head"), null);
});

test("the symbol reaches relay mapa racha as --simbolo", () => {
  const wt = worktreeDev();
  const llamadas = [];
  adjuntarMapa(
    { tool: "grep", sessionID: "ses-3", input: { pattern: "Racha", path: "crates" } },
    wt,
    (args) => { llamadas.push(args); return ""; },
  );
  assert.deepEqual(llamadas, [[
    "mapa", "racha", "ses-3", "--herramienta", "grep", "--objetivo", "Racha crates",
    "--simbolo", "Racha",
  ]]);
  // Una lectura que no es búsqueda de identificador no agrega el flag.
  adjuntarMapa(
    { tool: "read", sessionID: "ses-3", input: { filePath: "a.rs" } },
    wt,
    (args) => { llamadas.push(args); return ""; },
  );
  assert.ok(!llamadas[1].includes("--simbolo"), llamadas[1].join(" "));
});
