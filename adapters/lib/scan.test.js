// ESCANEO-ACOTADO: a dev shell walk rooted outside the worktree is blocked
// with the nucleus verdict; everything else passes fail-open.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { enforceUnboundedScan } from "./shell_guard.js";

// A scratch dev worktree: `.git` pointer plus marker, like `relay dev_worktree`
// leaves in the gitdir of a managed worktree.
function scratchDev() {
  const base = mkdtempSync(join(tmpdir(), "escaneo-acotado-"));
  const repo = join(base, "repo");
  const gitdir = join(base, "gitdir");
  mkdirSync(repo, { recursive: true });
  mkdirSync(gitdir, { recursive: true });
  writeFileSync(join(repo, ".git"), `gitdir: ${gitdir}`);
  writeFileSync(join(gitdir, "scrum-dev.json"), JSON.stringify({ id: "T-1" }));
  const root = join(base, "inbox");
  mkdirSync(root, { recursive: true });
  return { base, repo, root };
}

const shell = (command) => ({ tool: "shell", sessionID: "s", input: { command } });
const BLOCKED = "bloqueado: unbounded-scan (find / scans outside the worktree; use /repo/wt).";

test("a blocked verdict throws verbatim", () => {
  const { repo, root } = scratchDev();
  assert.throws(
    () => enforceUnboundedScan(root, shell("find / -name x"), repo, () => `${BLOCKED}\n`),
    (err) => err.message.startsWith("bloqueado: unbounded-scan"),
  );
});

test("an allow and other tools pass without throwing", () => {
  const { repo, root } = scratchDev();
  let called = 0;
  const allow = () => {
    called += 1;
    return "";
  };
  enforceUnboundedScan(root, shell("find crates -name x"), repo, allow);
  enforceUnboundedScan(root, { tool: "read", sessionID: "s", input: { filePath: "x" } }, repo, allow);
  enforceUnboundedScan(root, shell(""), repo, allow);
  assert.equal(called, 1);
});

test("outside a dev worktree the nucleus is never asked", () => {
  const { root } = scratchDev();
  const plain = mkdtempSync(join(tmpdir(), "escaneo-acotado-plain-"));
  let called = false;
  enforceUnboundedScan(root, shell("find / -name x"), plain, () => {
    called = true;
    return BLOCKED;
  });
  assert.equal(called, false);
});

test("executor failure and a non-verdict pass fail-open", () => {
  const { repo, root } = scratchDev();
  enforceUnboundedScan(root, shell("find / -name x"), repo, () => {
    throw new Error("spawn failed");
  });
  enforceUnboundedScan(root, shell("find / -name x"), repo, () => "usage: relay scan decidir");
});
