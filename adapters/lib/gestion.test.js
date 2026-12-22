// The management root resolves from any subdirectory of the project: hooks
// pass the tool's cwd, and a subdirectory must not become the root (the PO
// was blocked by `copia-repo` from `crates/<x>`).
import { strict as assert } from "node:assert";
import { mkdirSync, mkdtempSync, writeFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { inboxRoot, raizProyecto } from "./gestion.js";

function proyecto() {
  const raiz = realpathSync(mkdtempSync(join(tmpdir(), "gestion-js-")));
  mkdirSync(join(raiz, ".agent-relay"));
  writeFileSync(join(raiz, ".agent-relay", "proyecto.toml"), 'gestion = "../g"\n');
  mkdirSync(join(raiz, "crates", "x"), { recursive: true });
  return raiz;
}

test("a subdirectory resolves to the project's declared management root", () => {
  const raiz = proyecto();
  const sub = join(raiz, "crates", "x");
  assert.equal(raizProyecto(sub), raiz);
  assert.equal(inboxRoot(sub), inboxRoot(raiz));
  assert.equal(inboxRoot(sub), join(raiz, "..", "g", "inbox"));
});

test("the nearest marker wins: a worktree pointer is a root of its own", () => {
  const raiz = proyecto();
  const wt = join(raiz, "crates", "x");
  writeFileSync(join(wt, ".git"), "gitdir: /nowhere\n");
  assert.equal(raizProyecto(wt), wt);
});

test("a linked worktree without its own local.toml inherits the main checkout's gestion", () => {
  const raiz = proyecto();
  const gestion = join(raiz, "..", "g");
  writeFileSync(join(raiz, ".agent-relay", "local.toml"), `gestion = "${gestion}"\n`);
  const wt = join(raiz, "wt");
  mkdirSync(wt, { recursive: true });
  const gitdir = join(raiz, ".git", "worktrees", "wt");
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(gitdir, "commondir"), "../..\n");
  writeFileSync(join(wt, ".git"), `gitdir: ${gitdir}\n`);
  assert.equal(inboxRoot(wt), join(gestion, "inbox"));
  // El local propio del worktree sigue mandando.
  const otra = join(raiz, "..", "otra");
  mkdirSync(join(wt, ".agent-relay"), { recursive: true });
  writeFileSync(join(wt, ".agent-relay", "local.toml"), `gestion = "${otra}"\n`);
  assert.equal(inboxRoot(wt), join(otra, "inbox"));
});
