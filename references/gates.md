# Gates without overfitting

A gate is code that blocks or accepts work: a test, a linter, a validator, a detector, a
threshold. Gates are what let the human trust work they didn't watch. They also overfit easily. A
gate that is adjusted until one known case passes stops measuring anything else.

## Estado de un gate

No leas `gates.jsonl`/`gate-cola.jsonl` a mano: espera el aviso del gate; si dudas,
`relay gate_cola estado <inbox|gestion> [G-NNN | PR-N | TICKET]…`. Imprime una línea por
gate (o por clave; con PR/ticket, la del pedido más reciente) con estado, tests, fallos,
duración, espera, sha y log. Salida 0 si encontró la clave, 2 si no. Es solo lectura: no
corre nada ni drena la cola.

## La fila de gates (GATE-SIMPLE)

Un solo gate corre a la vez (`gate_concurrencia`); la cola `gate-cola.jsonl` solo guarda lo vivo y tiene
dos tipos, con el merge primero:

- **Registro** (`registrar-pr`): no corre suite ni se encola. Comprueba firmas y origen; el
  rojo-sin-fix se retiró (dueño, 2026-12-08).
- **Entrega** (`entregar`): previa que corre solo la selección de tests afectados sobre el commit del dev.
  Verde da recibo; rojo nombra los tests y no escala a la completa.
- **Merge** (`mergear`): la fila fusiona main en la PR (F), corre la suite completa una vez sobre F y empuja
  ese mismo F a main, de modo que el árbol probado es el árbol mergeado. La fila de `gates.jsonl` por árbol es
  la evidencia; un rojo saca la PR de la fila y volver pide head nuevo.

No hay turnos aparte, rota entre gestiones, niveles de prioridad ni envejecimiento. Un fallo de infraestructura
(worker muerto o hijo sin veredicto) se reintenta una vez dentro de la fila. La suite completa a mano se rechaza
(SUITE-UNA-VEZ): solo corre dentro de la fila.

## A real failure this rule comes from

A detector of contradictory figures was tuned on one flagship case plus synthetic examples. On the
synthetic set it scored 23 of 25. A hidden set of real inputs from 7 different domains was then
measured:

- the detector blocked **all 7** genuine contradictions, scoring 0 of 7;
- its heuristics extracted single words from free text, and on real text they picked the wrong
  word every time;
- retries then taught the generator to stop declaring contradictions at all, which was the most
  valuable part of the output.

The fix kept as a hard failure only what code can verify well, such as an id that doesn't exist or
two values that don't differ. Everything heuristic became a **warning** for a human or a critic.
Results on the hidden real set went from 0/7 to 7/7.

## Rule: changing a gate

A change to a gate or a threshold, in either direction, needs all three:

1. **The human's OK, written in the ticket**, with the options considered and the measurement that
   motivates the change.
2. **Tests that must still fail.** The ticket lists the cases that must keep being blocked. A
   change that also makes those pass is a loosened gate, not a fixed one.
3. **A before/after measurement** on a hidden evaluation set, run by the PM. Record it with the
   code hashes as a baseline (`templates/` has no baseline template, because a table in the review
   is enough).

If a dev finds out mid-ticket that another gate would need to change, the dev **stops** and
reports. The dev does not change it.

### A test assertion is a gate

Rewriting an assertion so that one's own change passes is changing a gate, and a commit message
that says «gates intact» is a claim, not evidence. Before closing, the PM runs
`scripts/relay.py candados <repo> <ticket's shas>`: it prints every assertion line the commits removed
from a test file (a modified assertion counts, since its old line is gone), and exits 1 if there
is any. Each one is either justified in the report (a rewrite that keeps what the test blocks)
or goes to the human for the OK above.

In opencode the launcher does it on its own: when a dev it started finishes, `wake.py --reap`
runs the check over the dev's commits and sends the list to the PM, even if the dev already
reported. Commits the PM makes itself after the dev finishes are only caught by the PM's own
run. Why: in one project, 13 of the 21 commits that touched tests on one day removed assertions,
several under a message saying the gates were intact, and nobody looked.

## A red trunk: the ratchet

«Tests pass with exit 0» never holds once the trunk is red, and then every PM invents its own
close: «my lane is green», «the failures are someone else's». Each red makes the next one
invisible. In the project this skill comes from, the trunk carried 9 to 17 failing tests for days,
and tickets closed on top of them.

The fix is a ratchet, enforced by the gate and not by discussion:

1. A file versioned with the code (e.g. `scripts/fallos-conocidos.txt`) names the tests that fail
   today, one per line. The gate reads it **from the commit under test**.
2. `scripts/relay.py trinquete suite <log> <list>` rejects the commit if a test fails that is not in the
   list, if a listed test no longer fails (whoever fixes it removes it in the same commit, so it
   cannot come back), or if the suite never reached its summary.
3. `scripts/relay.py trinquete list <list> <parent's list>` rejects a commit that adds a name. Run it
   **before** any cache answers: the parent is not part of the code, so a cache keyed on the tree
   cannot see it. Bind only parents that already had the ratchet, so the list can be born.
4. The PO splits the list among the owners. An empty list is the end state, and then the ratchet
   is plain exit 0.

**One judge (VEREDICTO-UN-JUEZ, 2026-11-26).** Declare the list in the contract,
`fallos_conocidos = "scripts/fallos-conocidos.txt"` next to `junit`, and the core judges: a
failing JUnit case whose `classname > name` is listed does not count, an unlisted one turns the
gate red, and a listed one that passes is a warning. The project's `gate` command only produces
the report; it does not run its own ratchet, or there are two judges and they disagree.

**A red trunk has one rule (MAIN-ROJO-UNA-REGLA).** If the tree of `origin/main` has no green full run in the ledger and a real red row names failing tests, a PR whose failures are all among them waits (`rojo-base`), with no bounce and no revert; the `urgencias` role gets one notice per trunk SHA. The PR that fixes it gets a green gate and enters as usual. Nothing is written beyond the ledger and the one-line notice marker.

Seed the list from a run on a clean checkout of HEAD, never from the working tree. Test the
ratchet by mutation: removing any of the three rules must break its lock.

## Iteration cases versus validation cases

- **Iteration cases** are the examples the dev works against. The dev may see them and debug them.
- **Validation cases** are separate inputs used only to judge whether the work generalizes. They
  are chosen and run by the PM.
- A case used to iterate is spent for validation. Once a dev has tuned against it, it no longer
  proves anything.
- **Freeze the evidence.** Validation inputs are copied, hashed (sha256), and made read-only before
  a run, and the hash is compared after the run. A run that "passes" because its input was edited
  proves nothing.

## Hidden evaluation sets

- The hidden sets live in a folder the devs are told **never to read**. Every ticket prompt says
  so.
- The PM runs the measurements and publishes only aggregate numbers in files the devs read:
  precision, recall, and counts. Never publish item ids or content.
- Label the sets honestly: a synthetic set and a real set give very different numbers. Report both.

## Forbidden tests

- **«The real output of case X passes.»** That test encodes the overfit: it turns the flagship
  case into a constant.
- **Production code that names a known case.** Add a guard test that scans the production code for
  the names of the iteration and validation cases, and fails if any appears.
- **Tests built from items of the hidden set.** Use a new synthetic example, with invented names,
  that reproduces the shape of the problem.

## The evaluator must match the gate

When the gate evolves and the evaluation script does not, the measurement silently becomes wrong.
Two real examples:

- the gate had moved a condition from *failures* to *warnings*, and the evaluator still read only
  failures, so recall showed 0 everywhere;
- the evaluator matched ids by substring, so `C1` also matched `C16`, and hits were inflated.

Before you trust a measurement:

1. Check that the evaluator reads the same output channel the gate writes to.
2. Compare ids exactly, never by substring.
3. Run the evaluator against a case you know is good and a case you know is bad.

If the original evaluator belongs to a closed ticket, measure with an adapted **copy** and record
the difference. Don't edit the evaluator that produced the earlier numbers.

## Other gate lessons

- **The contract of a gate includes what it must NOT flag.** Include the false positives in the
  ticket. Without them, the "fix" lowers the threshold until something fires, and a noisy gate gets
  ignored.
- **A new gate that fails everything is probably wrong itself.** Before trusting it, run it on a
  case you know is good.
- **A green that comes from an emptied exception list is ambiguous.** Plant the violation the gate
  must catch, and confirm it fails again.
- **The gate's mtime must be older than the sprint.** If the verifier was edited while the
  verified thing was being "fixed", the evidence doesn't count.
- **A warning that fires on almost everything does not discriminate.** If it fires on 55 of 56
  items, report that, and don't present it as a safety net.
- **Probe the most obvious form of a rule, not the form the dev's test uses.** A rule meant to catch
  the literal phrase «No es X, es Y» must be tested with that exact phrase.
- **If the expected verdict equals the verdict of an empty input, assert the size too.** Count the
  items that were really measured.
- **Fixtures must not contain the token the gate forbids.** Watch comments and docstrings.

## Routine approvals the PM grants (APPROVALS-TO-PM)

Three rounds no longer wait on the PO:

- **A replacement that exists passes.** `candados-ok` with `--reemplazo
  <test::name>`: when every named replacement exists in the PR head, the
  registration accepts it without an owner message. A missing replacement
  refuses with its names; a removed assert with no replacement still routes
  to the owner.
- **Deleted functions go to the owner (D-340).** A removed assert testing a
  function the same PR deletes routes to the owner every time. With the
  owner's `relay away` window open it routes to `tecnica`, which grants it
  only when no deleted function has callers left in the head; each grant is
  listed in the away report.
- **PO signature only for the core.** A PR whose diff touches no protected
  zone needs only the PM's `revisar ok` plus a green gate; the engine merges
  it without `aprobar:tecnica`. Zones are globs from `proyecto.toml`
  (`[firma] zonas`), never hard-coded paths. A PR with UI keeps its preview
  rule, and an unreadable diff fails closed (it counts as touching).
