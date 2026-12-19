#!/usr/bin/env bash
# CI-WINDOWS-SELECCION: prints the nextest package selectors for BASE..HEAD:
# the workspace crates the diff touches plus every crate that depends on
# them (normal, dev and build edges, transitively).
#
#   ""               nothing to run (docs-only diff)
#   "-p a -p b"      the selection
#   "--workspace"    everything (fail-closed)
#
# Same rule as `{seleccion}` in relay-gate (crates/relay-gate/src/seleccion.rs),
# which no `relay` subcommand exposes; the graph here comes from
# `cargo metadata` instead of reading each Cargo.toml at HEAD.
# Fail-closed: a missing or unreadable base, or a change to a file that
# shapes every build (root manifest, lockfile, toolchain, cargo/nextest
# config, this workflow or this script), selects the whole workspace.
#
# Usage: scripts/ci-seleccion.sh BASE [HEAD]   (HEAD defaults to HEAD)
set -euo pipefail

base="${1:-}"
head="${2:-HEAD}"

if [[ -z "$base" || "$base" =~ ^0+$ ]] || ! git cat-file -e "${base}^{commit}" 2>/dev/null; then
  echo "--workspace"
  exit 0
fi

changed="$(git diff --name-only --no-renames "$base" "$head" | tr -d '\r')"

touched=()
while IFS= read -r f; do
  [[ -z "$f" ]] && continue
  case "$f" in
    Cargo.toml | Cargo.lock | rust-toolchain* | .cargo/* | .config/* | \
      .github/workflows/ci.yml | scripts/ci-seleccion.sh)
      echo "--workspace"
      exit 0
      ;;
    crates/*/*)
      d="${f#crates/}"
      touched+=("${d%%/*}")
      ;;
  esac
done <<<"$changed"

if [[ ${#touched[@]} -eq 0 ]]; then
  echo ""
  exit 0
fi

seeds="$(printf '%s\n' "${touched[@]}" | sort -u | jq -R . | jq -sc .)"

cargo metadata --format-version 1 --no-deps --locked |
  jq -r --argjson seeds "$seeds" '
    # folder under crates/ -> package name, for workspace members only.
    [.packages[] | {
        name,
        dir: (.manifest_path | gsub("\\\\"; "/") | split("/") | .[-2]),
        deps: [.dependencies[].name]
      }] as $pkgs
    | ($pkgs | map(.name)) as $names
    | ($pkgs | map(select(.dir as $d | $seeds | index($d))) | map(.name)) as $start
    | if ($start | length) == 0 then ""
      else
        # reverse closure: add every package depending on one already in.
        { out: $start, grow: true }
        | until(.grow | not;
            .out as $o
            | ($pkgs | map(select((.name as $n | $o | index($n) | not)
                                   and any(.deps[]; . as $d | $o | index($d))))
                     | map(.name)) as $new
            | { out: ($o + $new), grow: (($new | length) > 0) })
        | .out | unique
        | if length >= ($names | length) then "--workspace"
          else map("-p " + .) | join(" ") end
      end
  ' | tr -d '\r'
