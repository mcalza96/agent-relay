// No `git` in an agent session may wait on an editor: a message-less
// `git commit` or `git rebase --continue` is blocked unless a
// non-interactive editor is proven (session environment or `-c` flag).
import { strict as assert } from "node:assert";
import test from "node:test";
import {
  commitBringsMessage,
  interactiveEditorBlock,
  isEditorNonInteractive,
  messagelessDetail,
  needsCommitMessage,
} from "./git_editor.js";
import { isGitBlocked } from "./reglas_shell.js";

const neverShared = () => false;
const NO_ENV = {};

test("commit without a message is blocked when the editor would be interactive", () => {
  const r = isGitBlocked("git commit", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(r.blocked, true);
  assert.equal(r.regla, "git-interactive-editor");
});

test("rebase --continue is blocked when the editor would be interactive", () => {
  const r = isGitBlocked("git rebase --continue", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(r.blocked, true);
  assert.equal(r.regla, "git-interactive-editor");
});

test("message flags let commit through", () => {
  for (const cmd of [
    'git commit -m "hola"',
    "git commit --message=hola",
    "git commit -F /tmp/msg",
    "git commit --file=/tmp/msg",
    "git commit -C HEAD",
    "git commit --reuse-message=HEAD",
    "git commit --no-edit",
    "git commit -am hola",
  ]) {
    const r = isGitBlocked(cmd, "/tmp", neverShared, () => false, false, NO_ENV);
    assert.equal(r.blocked, false, `${cmd} must pass, got ${r.regla || "blocked"}`);
  }
});

test("a pinned session editor lets message-less commands through", () => {
  for (const env of [{ GIT_EDITOR: "true" }, { GIT_EDITOR: ":" }, { GIT_EDITOR: "cat" }]) {
    for (const cmd of ["git commit", "git rebase --continue"]) {
      const r = isGitBlocked(cmd, "/tmp", neverShared, () => false, false, env);
      assert.equal(r.blocked, false, `${cmd} with ${JSON.stringify(env)} must pass`);
    }
  }
});

test("an interactive editor keeps blocking", () => {
  for (const env of [{ GIT_EDITOR: "vi" }, { GIT_EDITOR: "vim" }, { GIT_EDITOR: "nano" }, { GIT_EDITOR: "" }]) {
    const r = isGitBlocked("git commit", "/tmp", neverShared, () => false, false, env);
    assert.equal(r.blocked, true, `${JSON.stringify(env)} must block`);
    assert.equal(r.regla, "git-interactive-editor");
  }
});

test("an in-command -c core.editor override is honored", () => {
  const ok = isGitBlocked(
    "git -c core.editor=true commit", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(ok.blocked, false);
  const okRebase = isGitBlocked(
    "git -c core.editor=true rebase --continue", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(okRebase.blocked, false);
  const vi = isGitBlocked(
    "git -c core.editor=vi commit", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(vi.blocked, true);
});

test("a leading VAR= assignment is not honored (tokenizer strips it before rules)", () => {
  // Pre-existing guard-wide behavior: `VAR=...` prefixes never reach any
  // rule. The supported one-shot spellings are `-c core.editor=true` and
  // the session environment.
  const r = isGitBlocked(
    "GIT_EDITOR=true git commit", "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(r.blocked, true);
  assert.equal(r.regla, "git-interactive-editor");
});

test("other git commands are unaffected by the editor rule", () => {
  for (const cmd of ["git status", "git log --oneline", "git diff", "git fetch origin"]) {
    const r = isGitBlocked(cmd, "/tmp", neverShared, () => false, false, NO_ENV);
    assert.equal(r.blocked, false, `${cmd} must pass`);
  }
});

test("needsCommitMessage only targets commit and rebase --continue", () => {
  assert.equal(needsCommitMessage(["commit"]), true);
  assert.equal(needsCommitMessage(["commit", "-m", "x"]), false);
  assert.equal(needsCommitMessage(["rebase", "--continue"]), true);
  assert.equal(needsCommitMessage(["rebase", "--abort"]), false);
  assert.equal(needsCommitMessage(["status"]), false);
});

test("commitBringsMessage covers the message spellings", () => {
  assert.equal(commitBringsMessage(["commit"]), false);
  assert.equal(commitBringsMessage(["commit", "-m", "x"]), true);
  assert.equal(commitBringsMessage(["commit", "-am", "x"]), true);
  assert.equal(commitBringsMessage(["commit", "--message=x"]), true);
  assert.equal(commitBringsMessage(["commit", "-F", "f"]), true);
  assert.equal(commitBringsMessage(["commit", "--no-edit"]), true);
  assert.equal(commitBringsMessage(["commit", "-t", "tpl"]), false);
  assert.equal(commitBringsMessage(["commit", "--allow-empty-message"]), false);
  assert.equal(commitBringsMessage(["commit", "--", "-m"]), false);
});

test("isEditorNonInteractive reads the GIT_EDITOR side only", () => {
  assert.equal(isEditorNonInteractive({ GIT_EDITOR: "true" }), true);
  assert.equal(isEditorNonInteractive({ GIT_EDITOR: "/usr/bin/true" }), true);
  assert.equal(isEditorNonInteractive({ GIT_EDITOR: "vi" }), false);
  assert.equal(isEditorNonInteractive({}), false);
  assert.equal(isEditorNonInteractive({ GIT_SEQUENCE_EDITOR: "true" }), false);
  assert.equal(isEditorNonInteractive({ EDITOR: "true" }), false);
});

test("messagelessDetail judges the whole segment including its own -c flag", () => {
  assert.equal(messagelessDetail(["commit"], {}), "git commit");
  assert.equal(messagelessDetail(["commit", "-m", "x"], {}), null);
  assert.equal(
    messagelessDetail(["-c", "core.editor=true", "commit"], {}),
    null);
  assert.equal(messagelessDetail(["-c", "core.editor=vi", "commit"], {}), "git commit");
  assert.equal(
    messagelessDetail(["-C", "/x", "rebase", "--continue"], { GIT_EDITOR: "true" }),
    null);
  assert.equal(messagelessDetail(["status"], {}), null);
});

test("interactiveEditorBlock tells how to unblock", () => {
  const msg = interactiveEditorBlock("git commit");
  assert.match(msg, /blocked: git-interactive-editor \(git commit\)/);
  assert.match(msg, /GIT_EDITOR=true/);
});

test("gh pr merge is blocked for every session, PO included", () => {
  for (const sesionPo of [false, true]) {
    for (const cmd of [
      "gh pr merge 123",
      "gh pr merge 123 --match-head-commit abc123",
      "gh pr merge 123 --match-head-commit=abc123",
    ]) {
      const r = isGitBlocked(cmd, "/tmp", neverShared, () => false, sesionPo, NO_ENV);
      assert.equal(r.blocked, true, `${cmd} sesionPo=${sesionPo} must block`);
      assert.equal(r.regla, "integrar-a-main");
      if (sesionPo) assert.match(r.detalle, /relay away merge <inbox> --pr <N>/);
      else assert.equal(r.detalle, "gh pr merge");
    }
  }
});

test("relay skill_al_dia --forzar still passes for the PO session only", () => {
  const cmd = "relay skill_al_dia /tmp/inbox --forzar";
  const po = isGitBlocked(cmd, "/tmp", neverShared, () => false, true, NO_ENV);
  assert.equal(po.blocked, false);
  const no = isGitBlocked(cmd, "/tmp", neverShared, () => false, false, NO_ENV);
  assert.equal(no.blocked, true);
  assert.equal(no.regla, "integrar-a-main");
  assert.equal(no.detalle, "relay skill_al_dia --forzar");
});
