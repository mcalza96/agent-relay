#!/usr/bin/env bash
# GATE-FASES-POR-DIFF: should the merge gate run a phase over the diff
# GATE_BASE..GATE_HEAD?
#
#   Usage: scripts/gate-fases.sh <clippy|windows>
#     exit 0  run the phase
#     exit 1  skip it: the diff cannot change that phase's verdict
#
# Env: GATE_BASE, GATE_HEAD (HEAD when unset).
# Fail-closed: a missing or unreadable base/head, an unreadable diff or an
# unknown phase all run the phase. Only the project's own `gate` phases
# call this; the core knows nothing of clippy or Windows.
#
# windows runs when GATE_BASE is missing or the diff touches a manifest,
# the lockfile, a build script, the toolchain or cargo config, or a `.rs`
# under crates/ that at GATE_HEAD names a platform marker (`cfg(windows`,
# `cfg(unix`, their `not(...)` / `any(...)` / `all(...)` and `cfg_attr(...)`
# forms, `os::windows`, `os::unix`, `target_os`, `target_family`):
# only such a file can hide a cross-platform break the host suite misses.
# clippy runs when GATE_BASE is missing or the diff touches a `.rs` under
# crates/ or any of those manifests.
set -uo pipefail

phase="${1:-}"
base="${GATE_BASE:-}"
head="${GATE_HEAD:-HEAD}"

run() { exit 0; }
skip() { exit 1; }

case "$phase" in
  clippy | windows) ;;
  *) run ;;
esac

if [[ -z "$base" ]] ||
  ! git cat-file -e "${base}^{commit}" 2>/dev/null ||
  ! git cat-file -e "${head}^{commit}" 2>/dev/null; then
  run
fi

if ! changed="$(git diff --name-only --no-renames "$base" "$head" 2>/dev/null | tr -d '\r')"; then
  run
fi

is_manifest() {
  case "$1" in
    Cargo.toml | Cargo.lock | crates/*/Cargo.toml | build.rs | */build.rs | \
      rust-toolchain* | */rust-toolchain* | .cargo/*)
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

while IFS= read -r f; do
  [[ -z "$f" ]] && continue
  if is_manifest "$f"; then
    run
  fi
  case "$f" in
    crates/*.rs)
      if [[ "$phase" == "clippy" ]]; then
        run
      fi
      # No pipe: with pipefail, `git show | grep -q` dies of SIGPIPE on a
      # large file whose marker comes first and would skip the phase.
      git grep -qF \
        -e 'cfg(windows' -e 'cfg(unix' \
        -e 'cfg(not(windows' -e 'cfg(not(unix' \
        -e 'cfg(any(windows' -e 'cfg(any(unix' \
        -e 'cfg(all(windows' -e 'cfg(all(unix' \
        -e 'cfg_attr(windows' -e 'cfg_attr(unix' \
        -e 'cfg_attr(not(windows' -e 'cfg_attr(not(unix' \
        -e 'cfg_attr(any(windows' -e 'cfg_attr(any(unix' \
        -e 'cfg_attr(all(windows' -e 'cfg_attr(all(unix' \
        -e 'os::windows' -e 'os::unix' \
        -e 'target_os' -e 'target_family' \
        "$head" -- "$f" 2>/dev/null
      code=$?
      if [[ $code -ne 1 ]]; then
        run
      fi
      ;;
  esac
done <<<"$changed"

skip
