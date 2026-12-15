#!/bin/sh
# TIEMPOS-SIN-TESTS: point the relay-cli test suite at a scratch machine dir.
#
# nextest runs this setup script before the relay-cli tests (see
# `.config/nextest.toml`); the `AGENT_RELAY_DIR` exported here is inherited
# by every `relay` binary the tests spawn, so `tiempos.jsonl` and every
# other machine-registry write lands in `target/tmp/agent-relay-tests`
# instead of the real `~/.agent-relay`. Tests that pin their own
# `AGENT_RELAY_DIR` (or clear the env with a temp `HOME`, like
# `baseline.rs`) keep their own isolation: an explicit per-command value
# always wins over this inherited one.
#
# FLAKY-AVISO-REPETIDO: mark the suite, so a `relay` child spawned by a
# test never runs a real skill publish: `skill_al_dia` exits early under
# `SCRUM_TEST_REPO` instead of printing `skill publish:` into an
# exact-stderr assertion (lanzar_retry_cli red in the #1817 merge gate).
set -eu
dir="$NEXTEST_WORKSPACE_ROOT/target/tmp/agent-relay-tests"
mkdir -p "$dir"
printf 'AGENT_RELAY_DIR=%s\n' "$dir" >> "$NEXTEST_ENV"
printf 'SCRUM_TEST_REPO=1\n' >> "$NEXTEST_ENV"
