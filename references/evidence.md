# Evidence: what a report must contain and how the supervisor verifies it

Agents fill gaps with plausible text. A report that says «tests pass» is a claim. What makes it
evidence is the exact command plus its output, and the supervisor's ability to reproduce it.

## Report format (the dev)

Every factual claim goes with a block like this:

````
```
$ <exact command>
<exact output>
```
````

Hard rules:

- **No `...` inside a block.** If you need to shorten the output, shorten it with a command and
  show that command (`tail -n 17`, `sed -n '40,60p'`, `grep -n`). Then the block is still a literal
  output.
- **No hand-written diffs.**
  - **Tracked files:** write the diff to a file once (`git diff -U3 -- <file> > /tmp/x.diff`), then
    paste filtered ranges of that file (`sed -n '12,40p' /tmp/x.diff`). Keep the `+` and `-`
    prefixes and the context lines.
  - **Untracked files:** git has no diff. Paste the current code with `sed -n '<range>p' <file>`
    and say that the file is untracked.
  - **Never claim an empty diff** without pasting the command that printed nothing.
- **No hand-written listings.** File sizes and times come from a real command (`ls -l
  --time-style=full-iso`, `stat`, `sha256sum`), pasted as is.
- **Times come from `date`.** Never estimate or invent a time. An invented time in a status row
  breaks the timeline that the supervisor uses to reason about what changed when.
- **Explain only what you know.** If you saw a test fail and don't know why, write «cause not
  investigated». A plausible explanation without evidence counts as false data.
- **Declare what you could not really run.** If something was only tested with mocks, say so in
  the summary.

## Evidencia visual: el dev no inicia sesión (dueño, 2026-11-13)

El dev no saca capturas ni hace verificaciones que necesiten login. No usa la cuenta del dueño, ni
cookies firmadas, ni cuentas de prueba, ni previews con sesión. Su evidencia es código, tsc, tests y
cualquier comprobación sin sesión. En el reporte deja la sección `## Qué mirar con sesión`: rutas,
viewport, tema y qué debe verse. El PO la usa para levantar un localhost y mostrársela al dueño. El
guard bloquea los intentos (regla `sesion-solo-po`).

Por qué: en una semana, 9 de 31 devoluciones fueron por capturas con el código ya aceptado. Para
conseguirlas, los devs forjaron la cookie del dueño contra producción.

- El supervisor **no devuelve** un ticket por falta de capturas. Si `Qué mirar con sesión` falta o es
  vaga, es una nota, salvo que el cambio no se pueda revisar sin ella.
- Un ticket o prompt no pide capturas al dev. Si la vista no necesita sesión (una página pública),
  la mira el PO en su localhost igual.

## Verification procedure (the supervisor)

1. **Open the artifact** at the declared path. Never review only the description.
2. **Re-run every pasted command** and compare its output with the report. Differences are
   findings. `relay check_report` automates the extraction and the comparison.
3. **Check the session log.** Most agent runtimes keep a log or database of the tool calls each
   session made: commands, file edits, timestamps.
   - Did the command in the report actually run?
   - When did it run, and in which session?
   - Which files did the session edit, and at what time?

   This is how you catch a listing that was never produced, a diff claimed empty for a file that
   was edited, or a test run that came from an older version of the code. Open the log read-only.
   See `adapters/` for the queries for specific runtimes.
4. **Check the times.** Compare the file mtimes and the session-log timestamps with the times the
   report gives.
5. **Check the scope.** Compare the diff with the ticket's criteria and
   with `## Decisiones fuera del ticket` (every path the ticket did not ask
   for must be named there with a why), then check that nothing outside
   the ticket's scope changed, the frozen inputs (use their hashes), and the gates. The ticket's
   criteria decide scope. The report's `## Criterios` table names one row per
   ticket point (`Qué hacer` / `What to do` items, `Criterio de cierre` /
   `Close` / `Done when` bullets) with the
   `file::symbol` that implements it and the `file::name` test that covers
   it, or `fuera: <reason>`. The `registrar-pr` notice to the PO carries
   that table (`fuera:` rows first): review it before any other evidence,
   and sign the work (`aprobar`) against it.
6. **Check the suites from the gate row**, over the exact commit tree: the full suite runs once
   per tree inside the gate, so do not run it again. If there are new red
   tests, check whether they come from another ticket in progress (look at mtimes) before blaming
   this one.
7. **Deja `revisar <id> ok|devuelve`** sobre el commit entregado si tienes un veredicto: el
   `ok` se acepta pero no hace falta; un `devuelve` vivo frena el merge. Lo escribe el supervisor
   o el PO, nunca el dev que entregó. La revisión que decide es la firma del
   PO (REVISION-UNICA-PO): con el motor encendido, esa firma encola el merge y lo integra el
   motor.

## Verdict

| Situation | Verdict |
|---|---|
| Any data is false or unverifiable: an invented listing, a hand-edited diff that changes content, an empty diff claimed for an edited file, an invented time, an explanation without support | **Returned**, even if the code is correct |
| All data is real, but the form breaks the rules: `+` prefixes stripped from a real diff, the top of a real output trimmed without showing the trimming command | **Closed with notes**. The notes go in the review so the next report avoids them |
| Everything matches | **Closed** |

Why this rule: the cost of a false report is not that one ticket. It is every later decision built
on it. A team where «the code was fine anyway» closes a ticket learns that evidence is optional.

## The supervisor is also checked

- The supervisor's own times come from `date` or from file mtimes.
- The supervisor must not leak hidden data (`references/gates.md`) into files the dev reads. If a review
  mentions a hidden item, remove the mention and record that you did.
