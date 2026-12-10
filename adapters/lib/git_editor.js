// Whether a git command would wait on an interactive editor, and whether
// the session proves otherwise. Shared by the shell guard; harness-agnostic.
const NON_INTERACTIVE_EDITORS = new Set(["true", ":", "false", "cat"]);

function editorCommandIsNonInteractive(value) {
  const first = String(value || "").trim().split(/\s+/)[0] || "";
  return NON_INTERACTIVE_EDITORS.has(first.split("/").pop());
}

// Whether the session environment proves git will not open an editor.
// Only the `GIT_EDITOR` side counts: that is what the commit step of both
// guarded commands consults (a pinned `GIT_SEQUENCE_EDITOR` alone still
// leaves `git commit` falling through to `vi`).
export function isEditorNonInteractive(env = process.env) {
  return editorCommandIsNonInteractive(env && env.GIT_EDITOR);
}

const MESSAGE_FLAGS = new Set(["-m", "--message", "-F", "--file", "-C", "--reuse-message"]);

// Whether `git commit <words>` already brings its message (or opts out of
// the editor), so git never prompts: `-m`/`--message`, `-F`/`--file`,
// `-C`/`--reuse-message` (with `=` or attached/short-bundle spellings) and
// `--no-edit`. Anything else (`-t`, `--allow-empty-message`, bare paths)
// still opens the editor.
export function commitBringsMessage(words) {
  for (let i = 1; i < words.length; i++) {
    const w = words[i];
    if (w === "--") return false;
    if (w === "--no-edit" || MESSAGE_FLAGS.has(w)) return true;
    if (/^--(message|file|reuse-message)=/.test(w)) return true;
    if (/^-[^-][a-zA-Z]*[mF]/.test(w)) return true;
  }
  return false;
}

// Whether `git <words>` would open an editor for a missing message:
// `commit` without message flags, or `rebase --continue`.
export function needsCommitMessage(words) {
  if (words[0] === "commit") return !commitBringsMessage(words);
  if (words[0] === "rebase") return words.includes("--continue");
  return false;
}

// Detail when `git <words>` (words after `git`, globals included) would
// wait on an editor for a missing message, or null when it cannot hang:
// anything but message-less `commit` and `rebase --continue`, or a session
// with a proven non-interactive editor (environment or the command line's
// own `-c core.editor|sequence.editor=`).
export function messagelessDetail(words, env = process.env) {
  let i = 0;
  let proven = false;
  while (i < words.length && words[i].startsWith("-")) {
    const opt = words[i++];
    if (opt === "-C") {
      i++;
      continue;
    }
    if (opt === "-c") {
      const [key, ...rest] = (words[i++] || "").split("=");
      if ((key === "core.editor" || key === "sequence.editor") &&
          editorCommandIsNonInteractive(rest.join("="))) proven = true;
      continue;
    }
    if (["--no-pager", "--paginate", "--no-optional-locks"].includes(opt)) continue;
    break;
  }
  const resto = words.slice(i);
  if (!needsCommitMessage(resto)) return null;
  if (proven || isEditorNonInteractive(env)) return null;
  return `git ${resto.join(" ").slice(0, 40)}`;
}

// Message for a blocked editor-bound command: how to give the message or
// prove the editor, in one place with the rule.
export function interactiveEditorBlock(detalle) {
  return `blocked: git-interactive-editor (${detalle}). ` +
    "This command opens an editor when no message is given and hangs a headless session. " +
    "Give the message on the command line (`git commit -m \"...\"`, `-F <file>` or `--no-edit`) " +
    "or run with `GIT_EDITOR=true`. Sessions the core spawns already pin it; this guard covers the rest.";
}
