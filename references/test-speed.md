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

## Shared fixtures, enforced in code (owner, 2026-12-17)

Test helpers diverge on their own: each dev writes its own `repo()` or `setup()`, and the copies
drift apart and grow slower. In agent-relay, 94 test files ran `git init` themselves through 52
near-identical local helpers. Those process-launching files took 74 % of the suite's time. A
prose rule did not stop it, so the policy is enforced in code:

- **One primitive per costly fixture.** Fixtures that launch processes or build state (a git repo,
  a mailbox, a service) live once in the project's test kit (agent-relay:
  `relay_core::testkit`). The costly state is built once per test binary and each test gets a
  cheap private copy.
- **A unicity test enforces it.** The project's primitive-uniqueness test (agent-relay:
  `crates/relay-core/tests/primitivas_unicas.rs`) fails any test file that builds that fixture by
  hand. Its message names the primitive to use.
- **Existing offenders sit on a list that only shrinks.** That is a ratchet: a new file on the
  list fails, and so does a file that already migrated but is still listed. Migration goes in
  batches and never needs one giant PR.
- **Orient before writing a fixture.** Run the structural tool first. With mcview:
  - `mcview --orient <test kit dir>` to see what the kit already offers;
  - `mcview --orient <file>` before migrating a file;
  - `mcview --duplicates` before and after, to show the copies going down.

  The pre-edit hook already lists same-name copies elsewhere, so a dev opening a file with its
  own `fn repo()` sees the others.
- **A time bound is not an assertion.** A test that fails only under load because a wait ran out
  gets a larger shared bound, and its assertions stay as they are. Confirm it is load: the same
  test fails on unrelated PRs, and its passing times sit near the bound. A healthy run must still
  return as soon as its condition holds.

What each role does:

- **The PO**, when the gate logs or a structural query show a fixture repeated across files, opens
  one ticket for the primitive, the unicity rule with its ratchet, and a first batch of the
  heaviest files, measured before and after. It does not open one ticket per slow test.
- **The supervisor** asks for the mcview outputs above in the dev's prompt, pasted literally. Before
  `revisar ok` it runs the uniqueness test again on the commit.
- **The dev** extends the primitive instead of writing a local helper. If the primitive lacks
  something, the dev adds it there, with its own test.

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

A bare test command in a dev worktree never returns its whole log: the
shared pre-tool guard rewrites it before the harness runs it, so the full
output lands in a file and only failures plus the summary line come back —
the same "run once, then filter" pattern above, with the cargo markers
spelled out (`FAILED`, `panicked at`, `failures:`, `test result:`,
`error`). The exit code stays the test runner's, so red still looks red.
Commands that already manage their output (redirects, pipes) are left
alone.

## Don't repeat, don't poll

- The full suite runs once per tree, in the gate. The dev runs only the affected files
  (`-p`/`-k` or the affected-module list), until the closing verification. The supervisor verifies
  with the gate row and never re-runs the suite. It re-runs every other pasted command anyway.
- Never wait with `sleep N` in a loop. Do not raise the timeout: anything
  past ~2 min (`entregar`, tests, clippy) goes only to the background.
  Continue with what does not depend on its result (the report, the next
  edit) and, if nothing is left, end the turn: the session resumes with
  the result. Wait in the foreground only for `wait <pid>` or a script
  that blocks on its own lock.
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
