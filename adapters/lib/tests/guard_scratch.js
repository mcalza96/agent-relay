// Scratch projects for the guard tests of every harness.
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, mkdirSync, mkdtempSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const ADAPTERS = resolve(dirname(new URL(import.meta.url).pathname), "..", "..");

const git = (dir, ...args) => execFileSync("git",
  ["-C", dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", ...args], { stdio: "pipe" });

// A project with its management folder, also reachable through a symlink, and
// a copy of the adapters whose `bin/relay` answers that the session was
// replaced (a stub at the process boundary: the source tree ships no binary).
export function scratch() {
  const base = realpathSync(mkdtempSync(join(tmpdir(), "edit-list-")));
  const skill = join(base, "skill");
  cpSync(ADAPTERS, join(skill, "adapters"), { recursive: true });
  writeFileSync(join(skill, "package.json"), '{"type":"module"}');
  mkdirSync(join(skill, "bin"));
  writeFileSync(join(skill, "bin", "relay"),
    '#!/bin/sh\n[ "$2" = relevada ] && echo "relevada claude ses-new"\nexit 0\n');
  chmodSync(join(skill, "bin", "relay"), 0o755);

  const gestion = join(base, "gestion");
  mkdirSync(join(gestion, "inbox"), { recursive: true });
  const repo = join(base, "repo");
  mkdirSync(join(repo, ".agent-relay"), { recursive: true });
  writeFileSync(join(repo, ".agent-relay", "proyecto.toml"), `gestion = "${gestion}"\n`);
  writeFileSync(join(repo, "a.rs"), "x\n");
  git(repo, "init", "-q");
  git(repo, "add", ".");
  git(repo, "commit", "-qm", "base");
  const link = join(base, "link");
  symlinkSync(repo, link);
  const dev = join(base, "dev");
  git(link, "worktree", "add", "-q", "-b", "dev", dev);
  writeFileSync(join(repo, ".git", "worktrees", "dev", "relay-dev.json"),
    JSON.stringify({ id: "T-1", gestion }));
  return { skill, gestion, repo, link, dev };
}
