# Test speed and single-run output

Slow suites make agents run them less often, cut them short, or report from memory. Fast suites
are a process tool, not a nicety.

## Protocol: unit and integration tests (owner, 2026-11-20)

Test time must not grow with every bug. The rule is enforced in code, not in prose:

- **Unit by default.** A unit test launches no real process (git, node, CLI). The guard in
  `scripts/tests/__init__.py` fails a unit test the moment it tries. Only a class or method marked
  `@integracion` (`scripts/tests/integracion.py`) may launch processes, and it should say which real
  behavior it verifies (ancestry, merges, worktrees).
- **Grandfathered list only shrinks.** The classes that already launched processes when the rule
  arrived are in `scripts/tests/procesos_permitidos.txt`. When one is marked or moved to doubles,
  delete its line and lower `TOPE_PERMITIDOS` in `test_protocolo_tests.py`. Never add a line.
- **Regression locks are born unit.** A new lock goes into its module's test file, with doubles,
  unless the bug lives in git's own behavior.
- **Where each layer runs:**

  | Who | Runs | Budget |
  |---|---|---|
  | Dev | unit tests of the touched module while working; once at the end, the gate's `afectados` selection | seconds; minutes once |
  | Gate (`entregar`/`registrar-pr`) | the full suite, once per tree | — |
  | main after merge | everything, non-blocking, alerts on red | 300 s at load < 10 |

- **Budgets:** 0.5 s per unit test (`[presupuesto-unitario]`), 10 s per test (`[tope-por-test]`).
  Both are warnings printed at the end of the run; the reviewer checks them.

## Make the suite fast early

- A parallel test runner (for example `pytest -n auto`, or a small runner that splits the test
  modules across N processes) cut a suite of about 400 tests from roughly 4 minutes to about 30
  seconds.
- Do it as one of the first tickets of any project where agents will run the suite many times.
- Keep the sequential command too, and compare both once. The same number of tests and the same
  failures mean the parallel runner is trustworthy.
- Cache expensive loads that many tests repeat, such as dictionaries or vocabularies. Key the cache
  on the path plus the mtime, and never let callers mutate the cached object.

## Run once, then filter

```
$ <suite command> > /tmp/suite.txt 2>&1; echo "exit=$?"
$ tail -n 5 /tmp/suite.txt
$ grep -n "FAIL\|ERROR" /tmp/suite.txt
```

- Don't re-run the suite to see a different part of its output.
- Paste the filtering commands as evidence, as `evidence.md` requires.

### Filtered test output (LECTURA-ACOTADA)

The dev's test command leaves the full output in a file and only returns
failures plus the summary line — the same "run once, then filter" pattern
above, with the cargo markers spelled out. The nucleus
(`relay-core::lectura_acotada::filter_test_output`) keeps exactly these
lines, so shell and code agree:

```
$ cargo nextest run --profile ci -p <crate> > /tmp/suite.txt 2>&1; echo "exit=$?"
$ grep -nE "FAILED|panicked at|^failures:|test result:|^error" /tmp/suite.txt
```

An all-green run returns just its `test result:` lines; a red one returns
only the failing tests and their locations. Never paste a whole suite log
into context.

## Don't repeat, don't poll

- The full suite runs once per tree, in the gate. The dev runs only the affected files
  (`-p`/`-k` or the affected-module list), until the closing verification. The PM verifies
  with the gate row and never re-runs the suite. The PM re-runs everything anyway.
- Never wait with `sleep N` in a loop. Wait once, in the foreground: `wait <pid>`, the command
  itself with a long enough timeout, or a script that blocks on its own lock. If it takes longer
  than the timeout, raise the timeout.
- Why: on one project, three days of dev sessions spent 66 minutes in `sleep` polling and 36
  minutes re-running a suite that had already passed, against 235 minutes writing code.

## Timeouts

- The tool timeout must be at least as long as the command. A suite killed by the agent's own
  timeout looks like a hang, and agents then "report" from partial output.
- Put the expected duration in `EPIC.md` next to each suite command.

## Environment

- **Host versus container paths.** State in `EPIC.md` which path each command uses.
- **Secrets.** Pass them with an env file (`--env-file`). Never print, cat, or copy them into a
  report.
- **Independent checks in parallel.** If the agent's tool supports parallel calls, run the
  independent suites at the same time.
- **Test the expensive step with N=1 before N=8.** A missing binary in a background PATH failed
  8 of 8 jobs at once.
