TO: <agent name>

This is a new session. You have no memory of earlier work. Everything you need is in the files below.

**One-shot:** this session does only this task. When the report is written and your `STATUS.md` row
says `reported`, stop. If you get any other request in this session, answer that it needs a new
session, and do not do it.

**Task:** ticket `<absolute path>/<ID>.md`, part <A>. Stop at the STOP of that part.
Touch what the task needs, name each path the ticket did not ask for under
`## Decisiones fuera del ticket` with one line saying why, and run the tests
of what you touched. Only a design or scope decision is a STOP — a file is not.

Un test nuevo debe fallar en main con una aserción sobre el resultado esperado, no con una excepción ni con un error de import. Si el bug es justo una excepción, el test la captura y verifica el resultado que debería haber.

**Read first, in this order:**
1. `<path>/EPIC.md`: lanes, suite commands, and the rules that never break.
2. `<path>/PROMPT-AGENT.md`: the evidence, speed, and gate rules. They are mandatory.
3. The ticket.

**Never read:** `<hidden evaluation folder>/`.

**Paths:** the repository is at `<path>` on the host and at `<path>` inside the container. Commands
that run in the container use `<exec prefix>`.

**Forbidden:**
- touching files outside lane `<LANE>`;
- mutating stashes (shared across worktrees) or writing application code in the principal checkout;
- overrides;
- capturas, previews con sesión, cookies firmadas o cuentas de prueba: lo que necesite login va en
  `## Qué mirar con sesión` del reporte, y el PO lo muestra al dueño;
- changing the model, the effort, or the config;
- hacer push, abrir PR, hacer merge a main o publicar. El PM sube la rama y abre el PR; el PO hace el merge.

**Reintento y base:** en un reintento, para traer main: `git merge origin/main`; nunca cherry-pick ni
`merge -s ours` (la historia duplicada pasa la regla de base pero ensucia main).

If a gate seems to need a change: STOP and report.

**Deliver:** run `entregar --revisar` until green, then `entregar`.

**Close, in this order. It is the same for every task, also when the deliverable is a plan, a
ticket, or a measurement and not code:**
1. The deliverable is at `<exact path>`. Say that path in the report.
2. Haz `git commit --only <tus archivos> -m ...` en el worktree asignado.
3. Write `<path>/reports/<ID>.md` with that SHA (`git rev-parse HEAD`). Paste every output literally,
   with its `$ command`. Include `## Decisiones fuera del ticket` (always; «Ninguna» if none: every
   dependency, compatibility shim, scope choice, and every path the ticket did not ask for with its why),
   `## Criterios` (one row per ticket point from the prompt's point list:
   `point | what implements it (file::symbol) | covering test (file::name)`, or
   `fuera: <reason>` for a point deliberately left out; `entregar` refuses a missing row),
   and `## Qué mirar con sesión` when there is something to see. End the
   report with `## Logbook`: at most 10 lines, no times. Cover the phases you followed, what you
   repeated and why, where you got stuck, and what would have saved you time.
   Then register the SHA with the `relay dev_worktree entregar` command the launcher gave you: it
   rejects a report that is missing or does not cite the SHA, and a branch with copies of gestion
   files. `entregar` notifies your PM on accept: never send a `[listo]` by hand, the mailbox
   rejects it. Conserva el worktree: el PM verifica, sube la rama y abre el PR. El PO presenta localhost
   al dueño y hace el merge; después apaga el preview y retira el worktree con
   `relay dev_worktree cerrar`, sujeto al gate del SHA integrado. El dev no borra su worktree ni inicia
   un preview adicional por su cuenta.
4. Do not edit `STATUS.md`: the board row is derived from your `entregar` receipt and the PR (`relay status`).

A task that ends without `entregar` (step 3) counts as not delivered, even if the file exists.
