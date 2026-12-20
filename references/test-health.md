# Test health: what a test is worth, and how to keep the suite lean

A suite grows by agents. Each agent writes the scaffolding it needs, copies a
helper it saw elsewhere, and tests the function it just wrote. None of that is
wrong alone; together it gives a suite that is large, slow to change, and
weak at catching regressions. This file says what a good test is, how to
review the suite on a schedule, and the rule that keeps the fix clean.

Speed and fixtures are in `references/test-speed.md` («Shared fixtures,
enforced in code»); this file does not repeat them.

## What a test is worth

A test is worth the regressions it catches, not its lines or its count.

- **Test the public surface.** Test a command, a rule, or a primitive's
  contract, never a private helper. A test that mirrors one internal function
  breaks on every refactor and catches nothing the surface test would miss.
- **One table, not ten copies.** Cases that differ only in their inputs go in
  one table-driven test. When the input space is large, use a property test
  (`proptest` is already a dependency).
- **One double per trait, with a contract.** A fake world implements the same
  trait as the real one, lives in the testkit, and passes the same contract
  test as the real one. A fake written per test file drifts from the real one.
- **Hermetic.** A test writes only under its own temp dir: no `$HOME`, no
  network, no shared state dir (TESTS-DIR-AISLADO).
- **A time bound is not an assertion** (see `test-speed.md`).
- **A test of dead code is dead weight.** Code that only its own test reaches
  is deleted with its test, or wired in; it is never kept «in case».

## The review recipe

The supervisor runs it after each ticket of the quality epic closes, and once a
week. Every number comes from these exact commands, so before and after can be
compared. The results are a dated row in
`epic-calidad-tests/reports/SUITE-HEALTH.md`.

| Measure | Command |
|---|---|
| Test lines / product lines | `find crates -path '*/tests/*' -name '*.rs' \| xargs cat \| wc -l` (and the same for `*/src/*`) |
| Tests and lines per test | `grep -rhE '^\s*#\[test' crates --include='*.rs' \| wc -l` |
| Product kept alive only by tests | `mcview --json --status ALIVE_NOT_PRODUCT --limit 100000`, without `tests/`, `#[cfg(test)]` modules and `*_pruebas.rs` |
| Exact copies in tests | `mcview --config <copy> --json --duplicates --all`. The copy is `mcview.toml` without the `[duplicates]` exclude block and with an absolute `root` |
| Raw uses outside a primitive | `mcview --primitives` |
| Suite time and slowest modules | The `PASS [ Ns]` lines of the last full gate log, summed per module |
| Flaky tests | Tests that failed and then passed on the same tree in `.sesiones/gates.jsonl` |

Each finding becomes a ticket with a ratchet (see `test-speed.md`). A finding
is a hypothesis until checked: `ALIVE_NOT_PRODUCT` and duplicates measure
structure, not execution. Check each one with `mcview --orient` and a grep
before deleting anything.

## The rule that keeps the fix clean

Fixing the suite must not grow the code.

- **No new gate phase, command or crate.** A new rule is a row in the
  existing table of `crates/relay-core/tests/primitivas_unicas.rs`. A new
  measure is a command in the recipe above.
- **Net lines go down.** Every quality ticket reports the line count of
  `crates/` before and after. A primitive that saves less than it adds is
  not merged.
- **Measure before you enforce.** A tool or check enters the gate only after
  a measured experiment shows what it costs and what it catches. Mutation
  testing (`cargo-mutants` on a PR's diff) is the next candidate.
