---
name: scrum-kanban-agents
description: "Agent Relay coordina entregas de software entre agentes dev, revisores y un supervisor: tickets, worktrees aislados, verificación de commits, PR, revisión automática por lentes y cierre comprobado tras el merge. Úsala para trabajo de desarrollo que requiere coordinación entre sesiones o agentes."
license: AGPL-3.0-only
metadata:
  version: 0.10.0
  tags: [scrum, kanban, supervisor, agents, verification, delegation, evaluation]
---

# Agent Relay — entrega verificada con agentes

El dev implementa un encargo en su worktree y entrega un commit con evidencia. El **motor**
lleva el pedido por sus estados: lanza al dev, registra la PR, lanza a los revisores, encola el
merge y arma el rework cuando algo vuelve. El **supervisor** (el PO: una sola sesión LLM
persistente, agnóstica de harness) escribe los tickets, resuelve lo escalado y audita; nunca está
en el camino normal. Presenta los cambios al dueño, firma y comprueba el cierre de preview,
worktree y rama. El dueño conserva las decisiones de producto y arquitectura.
El tablero registra el trabajo y su estado; el cierre exige una entrega verificable.

This skill is tool-agnostic. It works with any coding agent (Claude Code, opencode, Codex, Aider,
...) and with any board: a kanban CLI, an issue tracker, or a plain `STATUS.md` file.

## Comandos de `relay`

<!-- >>> generado por `relay generar` desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS); no editar entre marcas. -->
- `relay resolve` — supervisor exit from an escalated order (native): <inbox> <pedido> approve | return "<motivo>" | discard "<motivo>"
- `relay inbox` — buzones (native): send|leer|ack|check
- `relay control` — auditor's check of the last N minutes, read-only (native): <repo> [minutes]
- `relay panel` — panel: live global view (native)
- `relay medir` — mailbox and post-merge red metrics (native): buzon|rojos-post-merge <gestion> [...]
- `relay rendimiento` — read-only snapshot of time and resource use (native): <gestion> [--dias N] [--desde FECHA] [--json]
- `relay presupuesto` — tokens per dev intento and per PM per day (read-only): <gestion> [--dias N] [--json]
- `relay metricas` — honest metrics of a management (native): <gestion> [--dias N] [--json]
- `relay check_report` — report evidence blocks (native): <report> [--run] [--only N...] [--mask REGEX...]
- `relay dist` — distribution (native): build|publish|update
- `relay db` — read-only event database (native): pedido|ticket|pr|pendientes|esquema
- `relay wake` — manual wake (native): <inbox> <buzon> | --pm
- `relay stale_worktrees` — stale worktree sweep (native): [repo] [--reap] [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]
- `relay skill_al_dia` — installed skill freshness (native): <buzon> [--forzar]
- `relay away` — away mode (native)
- `relay build` — dist alias (native)
- `relay config` — project config (native): show|env-cache|cache-arbol
- `relay dev_worktree` — native actions plus the native help
- `relay estado` — board readout (native): [INBOX|GESTION|PROYECTO] [--rol R] [--json]
- `relay focus` — focus (native)
- `relay publicar` — dist alias (native)
- `relay install` — dist alias (native): [PROJECT]
- `relay status` — board (native)
- `relay trinquete` — ratchet (native)
- `relay update` — dist alias (native)
- `relay generar` — generated tree (native): [proyecto]
- `relay quien` — session mailbox (native): [cwd] [--sesion SID]
- `relay init` — create a management directory (native, idempotent): <gestion>
- `relay registrar` — register this session (native): --rol <rol> [--harness H] [--sesion ID]
<!-- <<< generado desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS) -->

When each daily command runs, and what to do with its output, is «When to run what» below.
Every command, daily and internal, with its group, is in `references/commands.md`.

## When to run what

Every command in these tables is daily use; the internal ones live only in
`references/commands.md`, where nobody runs them by hand. Commands are copy-ready:
placeholders are `<inbox>` (the management inbox), `<pedido>`, `<ID>`, `<SHA>`, `<gestion>`.

### Dev

| moment or question | run | what you get, and what to do with it |
|---|---|---|
| How do I deliver? | `relay dev_worktree entregar <inbox> --pedido <ID> --commit <SHA>` | the delivery is registered and the board row derives `reported`, or the refusal names what blocks it (fix that, commit a new SHA, deliver again) |
| My branch is behind or conflicts with main, before delivering | `git -C <worktree> merge --no-edit origin/main` | resolve the conflicts in your own worktree, commit only your files and deliver the new SHA; never cherry-pick. A clean merge needs nothing: integration merges main by itself |
| How do I read my test result? | `<suite command> > /tmp/suite.txt 2>&1; echo "exit=$?"; grep -n "FAIL\|ERROR" /tmp/suite.txt` | run the suite once into a file, then filter that file; never re-run it to see another part of its output |
| The trunk is red: are these failures already known? | `relay trinquete suite <log> <list>` | exit 0 only when every failure in the log is already in the known-failures list; the list can only shrink |
| Is my report's evidence literal before I deliver? | `relay check_report <report>` | flags edited or non-literal evidence blocks; `--run` also re-executes the pasted commands and diffs them |
| First turn of a session with no mailbox yet | `relay registrar --rol <rol>` | registers this session under its role; `--harness H` and `--sesion ID` when they differ from the defaults |
| Which mailbox is this session? | `relay quien` | prints this session's `{inbox, buzon}` as JSON; the box is null when no mailbox resolves |

### Reviewer (lente)

The lens never edits the head it reviews and never merges it.

| moment or question | run | what you get, and what to do with it |
|---|---|---|
| The head passes my lens | `relay dev_worktree revisar <id> ok` | records the lens verdict on that head; where the single PO signature decides, this verdict never replaces it |
| The head fails my lens | `relay dev_worktree revisar <id> devuelve --motivo "<motivo>" --causa <causa>` | a live `devuelve` brakes the merge; `--motivo` is required and `--causa` comes from the closed list in `relay dev_worktree revisar --help` |

### Supervisor (PO)

| moment or question | run | what you get, and what to do with it |
|---|---|---|
| What needs me now? | `relay inbox check <inbox>` | the messages left unread in every mailbox; act on each one, then close it with the ack row below |
| I acted on a message | `relay inbox ack <inbox> <mailbox> M-N...` | marks it read after acting; an ack alone never closes an `[encargo]` commitment |
| Which authorizations are still waiting? | `relay estado --rol tecnica` | the pending authorizations list; an open request closes when its mailbox answers citing its `M-NNN` |
| Why is this pedido not advancing? | `relay db pedido <ID> --inbox <inbox>` | the read-only event timeline of the pedido; the last transition names the blocker (the board row itself is `relay estado`) |
| How do I launch a ticket? | `relay inbox lanzar <inbox> --ticket <ID> --prompt <path> --repo <app>` | queues the dev; the launcher starts it, never by hand |
| How do I approve a PR head? | `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` | the PO signature over the exact registered head; with the motor on, the signature enqueues the merge |
| How do I return a PR? | `relay dev_worktree revisar <id> devuelve --motivo "<motivo>" --causa <causa>` | a live return brakes the merge until a new verdict replaces it |
| An order escalated to me: approve, return or discard it | `relay resolve <inbox> <pedido> approve \| return "<motivo>" \| discard "<motivo>"` | emits `Approved`, `Devuelto` or `Descartado`; only from `Escalated`, never on the normal path |
| How do I get deleted asserts authorized (candados)? | `relay inbox send <inbox> --pide candados-ok --ticket <ID> [--reemplazo <test::nombre>] "<motivo>"` | the typed request; the type resolves the authorizing mailbox, and without `--reemplazo` it goes to the owner: wait for the answer citing its `M-NNN`, then stamp the merge as in Common chains |
| A delivery never integrates and has to go | `relay dev_worktree descartar <inbox> --pedido <ID> --causa <causa>` | discards the delivery with a cause from the closed list, instead of closing it |
| Merge an approved PR | `relay dev_worktree mergear <inbox> (--pedido <ID> \| --pr <N>)` | queues the merge on the merge row: it merges main into the PR, runs the full gate once over that merge and pushes it; a red returns the PR |
| How does a PR of my own enter? | `relay dev_worktree registrar-pr <inbox> --pedido-propio [--ticket <ID>] --pr <N> --sha <SHA>` | creates my own pedido without a dev (po mailbox only, branch outside `dev/*` and `pm/*`); from there it is the normal path: my signature (or the owner's `/merge`) plus the merge row above |
| My PR merged by hand: close it out | `relay dev_worktree cerrar <inbox> --pedido <ID> --integrado <SHA> --sincronizar` | verifies idle session, integrated delivery and a green gate on the current SHA before removing worktree and branch |
| A delivered pedido conflicts with main | `relay dev_worktree reubicar <inbox> --pedido <ID>` | merges `origin/main` in the pedido's own worktree; resolve there, `git add`, then repeat with `--continuar` (or `--abortar`). A clean merge needs none of this: the merge row integrates it |
| Did the new skill get installed? | `relay skill_al_dia <buzon>` | the installed-skill freshness verdict for that mailbox; after an away merge, `relay skill_al_dia <buzon> --forzar` installs it without waiting for the next merge |
| A session is idle and must hear about something | `relay wake <inbox> <buzon>` | manual wake: delivers the mailbox's pending notice and confirms the session turns busy (`--pm` targets the PM) |
| What happened in the last N minutes? | `relay control <repo> [minutes]` | the auditor's read-only check of the last minutes |
| Post-merge reds since a date | `relay medir rojos-post-merge <gestion> --desde <FECHA>` | the post-merge red metrics of the management since that date (`--hasta`, `--json` available) |
| Mailbox load since a date | `relay medir buzon <gestion> --rol <rol> --desde <FECHA>` | unread and pending counts for that rol's mailbox (`--buzon <B>` instead of `--rol`) |
| Gate state in one line | `relay panel` | the live global view, including each gate's finished row over its exact commit |
| Re-run a report's pasted evidence myself | `relay check_report <report> --run` | exit 1 with the diff when a pasted output differs from re-running it, or a timeout |
| Worktrees a closed ticket left behind | `relay stale_worktrees <repo>` | lists the stale ones first; add `--reap [--older-than <H>]` to remove them, saving their work as `conserva/wt-<name>` |
| Start of session, after a compaction, before a verdict | `relay focus anchor <PATH> --epic <EPIC.md>` | prints the project and epic anchors; `relay focus check <FILE>` flags what lets an objective drift |
| I just edited `proyecto.toml` | `relay generar <app>` | regenerates the derived tree (including the command block above); commit it together with `proyecto.toml` |
| Is the build cache declared and applied? | `relay config cache-arbol <app>` | names what is missing per tree; `relay config cache-arbol --aplicar <app> [tree]` adds it |
| Is the owner's absence window open? Can an urgent PR merge? | `relay away status <inbox>` | the window state; merging is `relay away merge <inbox> --pr <N>`, only for a `<po>/*` branch with the window open and every check green |
| Create a management directory | `relay init <gestion>` | creates it, idempotent |

### Owner (dueño)

| moment or question | run | what you get, and what to do with it |
|---|---|---|
| How is everything going? | `relay panel` | the live global view of every pedido, gate and session |
| How does the board look, in machine-readable form? | `relay estado` | the board readout (`--rol R` for one role's view, `--json` for machines); the plain board is `relay status` |
| How do I open my absence window? | `relay away on <inbox> --until <HH:MM>` | the PO may then merge urgent `<po>/*` PRs; `relay away off <inbox>` closes the window early |
| How long does the flow take? | `relay rendimiento <gestion>` | the read-only snapshot of time and resource use (`--dias N`, `--desde FECHA`, `--json`) |
| How much does it spend? | `relay presupuesto <gestion>` | tokens per dev intento and per PM per day |
| What are the honest totals? | `relay metricas <gestion>` | the management's metrics with their sources, never a target |
| Answer an authorization request | `relay inbox read <inbox> <buzon>` | the unread requests; reply citing the request's `M-NNN` (and `relay inbox ack <inbox> <buzon> M-N...` once acted on) |
| Install the skill in a new project | `relay install <proyecto>` | writes the project entries and the plugin; `relay install <proyecto> --check` verifies and names the first problem if any |
| Ship a new relay | `relay dist build\|publish\|update` | build, publish or update the distribution; `relay build`, `relay publicar` and `relay update` are its aliases |

### Common chains

1. **Correct a returned delivery.** Commit the fix in the dev worktree →
   `relay dev_worktree entregar <inbox> --pedido <ID> --commit <SHA>` →
   the motor registers the PR → the lens records `relay dev_worktree revisar <id> ok`
   (or `devuelve …`) → `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` →
   `relay dev_worktree mergear <inbox> --pedido <ID>`.
   If the return came from a conflict with main, run
   `relay dev_worktree reubicar <inbox> --pedido <ID>` (and `--continuar`) before re-delivering.
2. **Enter a PR of my own (PO).** `relay dev_worktree registrar-pr <inbox> --pedido-propio --pr <N> --sha <SHA>` →
   my signature with `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` →
   `relay dev_worktree mergear <inbox> --pr <N>` → after the merge,
   `relay dev_worktree cerrar <inbox> --pedido <ID> --integrado <SHA> --sincronizar`.
3. **Authorize deleted asserts.** `relay inbox send <inbox> --pide candados-ok --ticket <ID> "<motivo>"` →
   the authorizing mailbox answers citing its `M-NNN` → stamp the merge with
   `relay dev_worktree mergear <inbox> --pr <N> --candados-ok "<motivo>"`.
4. **Resolve an escalated pedido.** `relay inbox check <inbox>` and `relay estado --rol tecnica` to see
   what waits → `relay db pedido <ID> --inbox <inbox>` to read why it stopped →
   `relay resolve <inbox> <pedido> approve`, `return "<motivo>"` or `discard "<motivo>"`.

## Equipo nuevo

1. Clona la skill y corre `relay install <proyecto>`. Ese comando instala las entradas del
   proyecto y el plugin `buzon-relay` de Claude Code, en `.claude/settings.local.json`.
2. Abre Claude Code en el proyecto y acepta el marketplace `agent-relay` cuando lo pida.
3. Comprueba con `relay install <proyecto> --check`. Debe decir `plugin buzon-relay: instalado`;
   si no, dice el primer problema que encuentra.

Si Claude Code no acepta el marketplace, el respaldo es
`claude --plugin-dir <skill>/adapters/claude/buzon-relay`. Sin el plugin, una sesión de Claude
no despierta sola cuando le llega correo. Detalle en `references/inbox.md`.

## When to use

- The work spans several sessions, several files, or several agents.
- Some pieces can be built in parallel.
- The human wants to decide and review, not to drive every step.

Don't use it for a single change (just do it), for open research, or for work that needs a live
human decision at every step.

## Roles, never collapsed

| Role | Who | Does | Does NOT |
|---|---|---|---|
| Stakeholder (dueño) | The human | Prioritizes, decides, accepts | Edit the board rows of others |
| Supervisor (PO) | Una sola sesión LLM persistente, agnóstica de harness, en el rol `po` | Escribe tickets, resuelve lo escalado (`relay resolve`), audita, presenta localhost al dueño (también lo que un dev no pudo verificar sin login: `sesion-solo-po`), firma (`aprobar`) y cierra preview/worktree con el gate integrado | Implementar lo que revisa; estar en el camino normal |
| Motor | La máquina de estados del binario `relay` | Lleva cada pedido por sus estados: lanza devs, registra PRs, lanza revisores, encola merges, arma el rework, maneja la vida del dev, deriva causas y escala | Decidir producto, diseño o alcance |
| Revisores | Sesiones LLM de un solo uso, una por lente y por head | Revisan el head con su lente; el veredicto combinado emite `Approved` | Implementar ni mergear lo que revisan |
| Dev | A fresh agent session for **one** task (one-shot) | Implementa, prueba, hace commits en su worktree y entrega SHA, reporte y bitácora | Hacer push, abrir PR, hacer merge o cerrar su ticket |
| Gate | Tests, scripts, hidden evaluation sets | Mechanical verdict | Get changed by the dev it judges |

Un revisor que edita el artefacto que revisa se revisa a sí mismo. El dueño decide; el supervisor
recomienda con evidencia y no decide por el dueño.

### El supervisor y el motor

El supervisor es **una** sesión persistente, no una por línea. Conserva su sesión entre tickets,
mantiene su buzón y sus anclas, y puede reanudarse cuando el PO termina su turno. Su memoria vive
en las épicas y los tickets; al retomar, relee el ancla del proyecto y de la épica.

El motor es quien mueve el pedido: el supervisor solo interviene en las excepciones. Desde
`Escalated` las resuelve con
`relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`, que emite
`Approved`, `Devuelto` o `Descartado`. Se le avisa solo si una excepción pasa N minutos sin su
respuesta o si algo requiere su decisión.

Los roles salen de `[roles]` en `.agent-relay/proyecto.toml`: el rol de un buzón se resuelve de
esa tabla, nunca de un prefijo en su nombre. Un rol declarado solo en `local.toml` es invisible
para el árbol generado.

### El motor lleva el pedido

Cada pedido va de lanzable → en curso → entregado → en revisión → aprobado → en cola → mergeado,
o a devuelto, descartado o escalado. Un rework es un `Reintentado` con base propia: no se
relanza a mano. El rojo de merge y el conflicto vuelven como dev one-shot armado por el motor
(`ROJO-MERGE-A-DEV`), y el veredicto devuelto también lo relanza el motor (`REWORK-POR-MOTOR`).
Antes de la ronda 3 el pedido se reintenta; en la ronda 3 se escala.

**Entrega caída por infraestructura.** Si `entregar` falla igual en varios devs por algo ajeno a
su código (regla, adaptador o gate), el PO arregla la causa y, para cada pedido con commit sin
entregar, corre `git -C <worktree> merge --no-edit origin/main` —nunca cherry-pick—, anota el SHA
nuevo en el reporte (que `entregar` exige citar) y ejecuta
`relay dev_worktree entregar <inbox> --pedido <id> --commit <sha>` desde el worktree. Los rechazos
por el código del dev los maneja el motor como rework.

## Two ways to run the board

- **Board mode**: a kanban tool spawns devs from cards. Read `references/board-mode.md`. The most
  important rule is that **assigning a card is starting it**.
- **File mode**: tickets are `.md` files, the board is `STATUS.md`, and each dev session starts
  from a `TO:` prompt. The human launches it, or the supervisor queues it for the runtime's
  launcher (`relay inbox lanzar`, opencode adapter: at most 10 devs per machine). Read
  `references/file-mode.md`. Use it when tests and evaluation sets matter more than automation.

Both modes share everything below.

## Project config: what goes where

Each application declares itself in two files under `.agent-relay/`:

| File | Versioned | Holds |
|---|---|---|
| `proyecto.toml` | yes, commit it | everything the flow reads: `gate`, `[roles.*]` (e.g. `[roles.dev] harness = "opencode"`), `[resources.cache]`, `[resources.heavy]`, `[topes]` |
| `local.toml` | no | only this machine's install data (paths, the owner's mailbox) |

A role or a cache declared only in `local.toml` is invisible to the generated tree and to other
machines. After editing `proyecto.toml`, run `relay generar <app>` and commit `proyecto.toml`
together with the regenerated files (`ORG.md`, `FLUJO.md`, README block) in one commit.

Build cache: declare it once in `[resources.cache]`; the launcher writes it into every dev
worktree's toolchain config (Cargo: `.cargo/config.toml`). Check any tree with
`relay config cache-arbol <app> [tree]` (`--aplicar` adds what is missing). Without it, every
dev compiles the whole project from scratch and the machine saturates.

## What nobody runs by hand

The core runs these; a PO or supervisor that runs them races it and breaks its locks:

- the launcher tick, the motor, the sweep (`relay lanzar`, `fondo`, `drenar`, `kickstart`);
- edits to `inbox/.lanzar/`, `inbox/.consumidores/` or `.relay/*.db`;
- a test suite in the shared checkout (devs test in their worktree; the full suite belongs to the gate);
- `gh pr merge` or `git push` to main (only `mergear`, or the owner).

Which daily command answers which moment is «When to run what» above; the internal
commands and their warning stay in `references/commands.md`.

## Ticket lifecycle (estado derivado)

`pending → in progress → reported → closed` NO se escribe: `status.estado_derivado` lo calcula
desde los recibos `inbox/.lanzar/*.delivery` (con `wake_nucleo.vivo_para`) y desde `origin/main`.
Los lectores pasan por `inbox._filas_status`; un ticket con entrega integrada sale `closed` sin
que nadie toque la celda. Las PR abiertas salen `reported`; una entrega sin integrar, `in progress`.

A mano solo quedan las decisiones: `deferred`, `dropped` (final, siempre con
`relay status marcar … dropped --nota "<porqué>"`) y `returned`, además de las notas de la celda.
`deferred` sale con `relay status reactivar … --nota "<porqué>"`; `dropped` no sale.
`relay status marcar … in progress|reported|closed|pending` se rechaza y dice que se derivan.
El barrido ya no cierra filas: `relay status` deriva el estado (`estado_derivado`) y lo
escribe con `sincronizar`. El flujo Git y sus evidencias están en `references/file-mode.md`.
Cada pedido va a su propia PR; no hay ramas de línea (`pm/<línea>`, retiradas el 2026-12-17). Con PR en revisión el motor sigue lanzando los tickets siguientes sin choque.
- Each dev edits only its own row on the board.
- A return goes to a **new dev session**, with a self-contained prompt that lists only what must be
  fixed (`references/prompts.md`).
- **One session, one task.** A session ends when its task's report is written. The next task,
  even for the same agent, starts a new session (rule 8).

## The thirteen rules

1. **Evidence is literal.** Every claim in a report comes with the exact `$ command` and its
   output, pasted as is: no `...`, no hand-written diffs, no hand-written `ls -l`, no estimated
   times. Read `references/evidence.md`.
2. **The gate verifies tests; nobody re-runs the suite.** Para el estado de un gate en una línea, ver `references/gates.md` «Estado de un gate» y usar `relay panel`. The supervisor checks the gate
   row in the `gate.finished` events over the exact commit tree and does not run the suite
   again: `entregar` runs only the affected selection over the dev's commit, `registrar-pr`
   runs no suite, and the full suite runs once in `mergear`, over the merge commit F that
   is then pushed to main (one gate at a time). The supervisor still re-runs every
   other pasted command and compares the output, and
   checks the dev's session log. A report is a claim, not evidence.
   Puede dejar `revisar <id> ok|devuelve` (el supervisor, nunca el dev que
   entregó): el `ok` se acepta pero no hace falta; un `devuelve` vivo frena el merge. La revisión
   que decide es la firma del PO (REVISION-UNICA-PO).
3. **Verdict rule.** Any false or unverifiable data means **returned**, even if the code is right.
   If only the form is wrong and no data is false, the verdict is **closed with notes**.
4. **Gates don't overfit.** A change to a gate or threshold needs three things:
   - the human's OK, written in the ticket;
   - a test that must still fail;
   - a before/after measurement on a **hidden** evaluation set the dev never sees.

   Cases used to iterate and cases used to validate are kept separate. A test assertion is a gate:
   la prefirma de `entregar` lista cada assert que los commits del ticket quitaron; la lente inverso
   clasifica cada uno (mantiene lo que el test bloquea o propone reemplazo) y el sello
   `mergear --candados-ok` lo cierra o escala (`CANDADOS-POR-LENTE`); sin ese sello el merge no pasa.
   Read `references/gates.md`.
5. **Prompts have an addressee and stand alone.** Every prompt starts with `TO: <agent>` and
   assumes a brand-new session, with no memory of this one.
6. **Fast, single-run tests.** The dev runs only the affected modules (`-p`/`-k` or the
   affected-module list); the full suite belongs to the gate, which runs it once per tree.
   A suite is run once to a file, and then that file is filtered. The
   timeout is at least as long as the command. Costly fixtures (a git repo, a service) come from
   one shared primitive, enforced by a uniqueness test whose list of offenders only shrinks; the PO
   tickets the primitive, never each slow test. Read `references/test-speed.md`.
   What a test is worth, and the review recipe that keeps the suite lean
   without growing the code: `references/test-health.md`.
7. **Finish on purpose.** When tickets appear faster than they close, write a closing plan:
   - a result-based definition of done and a few steps;
   - everything else frozen;
   - no new ticket unless it comes from a failure seen in those steps.

   Read `references/closing.md`.
8. **One-shot devs, strictly.** Each dev session receives exactly one task: one ticket part or
   one return. It completes the report in place (the launcher creates it
   first; `entregar` recreates it when missing), registers it with
   `entregar`, and stops (the board row is derived; it does not edit it). It does not
   accept a second task, a follow-up question, or a «while you're at it».
   - Questions for the dev go into the next task's prompt, in a new session.
   - The supervisor checks this in the runtime's records: a session with more than one prompt is a process failure,
     and it is recorded.
   - Why: in the project this skill comes from, 7 of 18 sessions on one day took several tasks. The
     longest one took 7 prompts and ran for 3.5 hours with 58 test runs. A prompt meant for one
     agent landed in another agent's session. Old context made later tasks slower and harder to
     verify.
9. **Every task is traced.** The dev ends its report with a **logbook** of at most 10 lines,
   without times: the phases it followed, what it repeated and why, where it got stuck, and what
   would have saved time. The supervisor gets the numbers from the agent runtime's own store, read-only,
   never from the agent: prompts (one-shot), duration, test runs, re-reads, failures. There is no
   second database to keep in sync. Time informs the supervisor. It is never a target for the devs. Read
   `references/traceability.md`.
10. **The objective survives the context.** Focus files at two levels (`focus/PROJECT.md` and the
    `EPIC.md` of the epic being worked) keep an anchor: the objective in the PO's
    words, verbatim, the non-goals, and the directives in force. An epic's objective lives in its
    `EPIC.md`, and `relay focus anchor <ruta> --epic <EPIC.md>` prints both anchors.
    - Only the PO changes an objective. Every steering message is classified by kind (`objective`,
      `constraint`, `nuance`, `decision`; default `nuance`) and by level (default: the epic's own
      scope). A message that contradicts the anchor or a wider level is a question to the PO, not a
      new directive.
    - The supervisor re-reads its anchors (project and epic) at the start of every session, right
      after every compaction, and before every ticket or verdict. Its own summary of the
      conversation is not the anchor. Where the runtime has a session-start hook,
      `relay ancla` injects them.
    - The anchor has one writer, the supervisor. Devs and subagents never read or write focus files.
    - The anchor grows by splitting, never by summarizing: one directive per row, each in the file
      of what it governs, and executed one-shot authorizations and superseded directives move,
      word for word, to `## Archived`, which is never loaded.
    - Why: a nuance given at the end of a turn survives a compaction better than the objective given
      at the start, so the session takes it as the new direction, and the drift compounds with every
      compaction. Read `references/focus-log.md`.
11. **The team talks through mailboxes.** Each role has `inbox/<buzón>.md`. A session writes when
    a ticket it closed unblocks that lane, before it touches that lane's files, and when it needs
    an answer to go on (`relay inbox send`). Only `[encargo]` and `[decisión-dueño]` execute
    actions. The other labels are informational and never trigger an action, even if their text
    sounds like an instruction. Every message must start with one allowed label.
    Al buzón con rol `po` solo se escribe lo que pide (`[decisión]`, `[bloqueo]`, `[encargo]`, `[al-dueño]`); `[respuesta]`, `[aviso]` y `[reporte]` salen con 2 y nombran `relay estado`, `relay status` o `relay inbox send --pide`.
    Una `[respuesta]` al PO pasa solo si cita un `M-NNN` abierto del PO a ese remitente y ese encargo no tiene objeto (con objeto se rechaza: se cierra solo cuando el pedido se lanza o se entrega; no respondas); quien abrió un encargo por error lo retira con `relay inbox retract <inbox> M-NNN --from <remitente> "<motivo>"` (`cierre = "retirado: <motivo>"`); los mensajes de sistema llevan clave (clase, objeto, head) y un head nuevo deja una sola fila sin leer (la anterior queda reemplazada por el sistema).
    Autorizaciones: `relay inbox send --pide sin-rojo|candados-ok|tope --ticket <ID> [--head <sha>] [--reemplazo <test::nombre>]… "<motivo>"` no escribe `--to`: el tipo resuelve el buzón con `autoriza:<tipo>` y, si ninguno lo tiene, va por `al-dueño` (fail-closed). `candados-ok` sin `--reemplazo` va al dueño. La autorización queda abierta hasta que ese buzón responda citando su `M-NNN`; `relay estado --rol tecnica` la lista en «Autorizaciones pendientes».
    REVISION-UNICA-PO (owner 2026-12-19, replaces the old approvals-to-mailbox rule): every PR, inside or outside the `[firma]` zones, merges on the PO's signature (`aprobar`) over the registered head plus a green gate. The supervisor's `revisar ok` is accepted but never required; a live `devuelve` still brakes. `[firma] zonas` no longer exempts a PR from the signature, it only governs where the automatic reviewers may decide; with `[revisores] decide = "aprobar_fuera_de_zona"` a unanimous round signs in the PO's place outside those zones when the PR deletes no assertion, and returns and escalations still go to the PO; a PR with UI keeps its preview rule.

    The supervisor reads them first and acks them after acting, and `relay inbox check` flags the
    ones left unread. A message to an idle session wakes it (no cap on wakes; past
    TOPE_REENVIOS it gets a summary and an ATASCO). The supervisor never waits on a dev: when a dev it launched finishes without
    writing to it, the runtime tells the supervisor within a minute. `inbox/` is live state, not history:
    it stays out of git. El barrido de 5 minutos también detecta PRs abiertos listos contra main
    y avisa al PO por PR/HEAD aunque nadie más haya avisado. Read `references/inbox.md`.

    **A commitment closes with the act, never with an ack.** An `[encargo]` with `--objeto`
    (a PR or a ticket) opens a commitment for its addressee. A person's `[encargo]` to the PO
    mailbox opens one too, with or without `--objeto` (closes on the object's outcome when it
    declares one), while a system sender's `[encargo]` to the PO opens none. If nothing new
    happens on that object for 30 minutes, the commitment escalates to the supervisor and then
    to the owner (a commitment held by the PO itself skips the supervisor rung and goes
    straight to the owner). The engine closes
    it when the event happens: the PR merges, the gate turns green, the ticket closes. An ack
    leaves it open. `relay compromiso mios <inbox> --buzon <B>` lists each open commitment, how
    long it has been quiet, and its next action. The stop hook and the idle plugin show the same
    list. Before ending a turn, act on each row, or say why it is waiting and on whom.
12. **Un worktree temporal por encargo.** El lanzador crea cada dev desde `main` y registra repositorio, base, rama y
    directorio. El dev entrega un commit con `relay dev_worktree entregar`. El motor registra
    la PR del pedido con `registrar-pr --pedido`: una PR por pedido;
    si la rama quedó atrasada con fusión limpia, `mergear`
    la integra y no se reubica: `reubicar` rechaza esa puesta al día limpia de una PR registrada.
    Solo con conflicto se reubica en el worktree del pedido con
    `relay dev_worktree reubicar` (resuelve allí los conflictos, nunca en una rama paralela ni con
    cherry-pick: la cabeza transplantada se rechaza). Luego se hace push de la rama, se abre el
    PR y se registra su identidad/head real con `registrar-pr`: registrar no corre suite (comprueba firmas
    y origen); `mergear` encola en la fila, que fusiona main en la PR (F), corre la completa
    una vez sobre F y empuja ese mismo F a main; en rojo devuelve la PR. El supervisor puede dejar
    `revisar <id> ok|devuelve` (el `ok` no hace falta; un `devuelve` vivo frena). `registrar-pr`
    avisa al PO (nadie escribe ese aviso a mano); el PO firma con la firma única del rol y, con el
    motor encendido, esa firma encola el merge y lo integra el motor; sin la firma no se encola
    («faltan aprobaciones …»).
    No hay comando de vista previa (PREVIEW-FUERA, dueño 2026-12-07): `registrar-preview` solo
    registra «sin preview» (`references/pr-preview.md`).
    Con la firma del rol sobre el SHA exacto (sin UI basta la firma técnica más el gate; con UI el rol firma tras presentar el preview; nunca dos firmas del mismo actor) hace merge y cierre en un comando, `relay dev_worktree mergear <gestion/inbox> --pr <N>`
    (mergea solo el head revisado, cierra y la fila pasa a closed derivada). Antes del merge exige firmas y candados, y el gate corre sobre la fusión F (el árbol que llega a main);
    si main avanzó, mergear la integra sola dentro de la fila; si mergear rechaza por conflicto de texto,
    el motor arma el rework del pedido. Es la única entrada a main: la guarda bloquea `gh pr merge` y `git push`
    a main de la aplicación. No hay retoque propio: un PR sin pedido no mergea; `mergear --pr <N>`
    sin pedido registrado rechaza y manda a crear el pedido, y todo cambio del rol va como pedido
    que el motor asigna (dueño, 2026-11-24). Única excepción: un PR que el PO abrió él mismo (rol `po`, rama
    que no es `dev/*` ni `pm/*`, autor la cuenta de la forja con que corre) entra con
    `registrar-pr --pedido-propio --pr <N> --sha <head> [--ticket <ID>]`, que crea un pedido sin
    dev (con `--ticket`, el pedido es de ese ticket: no se relanza mientras la PR viva y su cierre
    cierra el ticket); de ahí en adelante todo es igual: basta la firma del PO, o el `/merge` del
    dueño sobre el último commit. A mano, tras el merge, apaga su
    preview, sincroniza main y ejecuta
    `relay dev_worktree cerrar <gestion/inbox> --pedido <ID> --integrado <SHA> --sincronizar`:
    exige sesión idle, entrega integrada y gate verde del SHA actual antes de eliminar worktree
    y rama. El gate sale de `gate = "<comando>"` en `.agent-relay/proyecto.toml` (p. ej. `gate = "npx tsc --noEmit && npx vitest run"`); una entrega que no se integra, o que un relanzamiento dejó `superseded`, se retira con `descartar --causa CAUSA` (CAUSA de la lista cerrada del ticket RELANZAR-MOTIVO) en vez de cerrarse. El PO reutiliza ese PR y registra el preview con `registrar-preview` (o `--sin-preview`
    explícito); el cierre verifica identidad del proceso, apagado y puerto libre. Si falla,
    conserva la entrega. No se sustituye por unlock/remove/branch manuales. El barrido genérico conserva estas entregas. Los stashes son globales: no se mutan
    tampoco desde un worktree.

    Vía urgente: solo con la ventana de ausencia del dueño abierta. El dueño la abre con
    `relay away on <inbox> --until HH:MM`; el PO consulta `relay away status <inbox>` y mergea con
    `relay away merge <inbox> --pr N`, que solo acepta una rama `<po>/*` con la ventana abierta y todos los chequeos en verde
    (rechaza nombrando el primero que falla).
    Después ejecuta `relay skill_al_dia <inbox> --forzar` para instalar la skill sin esperar al próximo
    `mergear`. Sin ventana, la PR la mergea el dueño a mano. Nunca un `gh pr merge` suelto: el guard
    lo bloquea, igual que `away on` y `--forzar` para agentes.

    **The shared checkout is nobody's to clean.** Several agents work in the same checkout, tree,
    and index. An agent commits only its own files (`git add <new file>`, `git commit --only
    <files>`) and never stashes, checks out, restores, resets, cleans, `add -A`s, `commit -a`s, or
    amends there; it needs a clean tree, it uses its own worktree. The opencode adapter enforces it
    (`guard.js`). Why: in the project this skill comes from, 20 sessions stashed in the shared
    checkout in three days, and one wiped every mailbox.

    **A subagent is never the supervisor or a dev.** The supervisor is a top-level session with a
    mailbox; a dev comes from `relay inbox lanzar` in its own worktree. Subagents are for side
    analysis only. `guard.js` blocks a subagent that poses as a mailbox role or as a dev. Why
    (2026-11-10): one PO made 78 mailbox subagents and 37 «Dev» ones; their mailboxes stayed empty
    and 100 of 152 «dev» subagents committed in the shared checkout.

13. **Orient before touching code.** Before changing code, the dev and the supervisor ask a structural
    tool what is already there. A duplicate is born from code nobody looked at. With mcview:
    - `mcview --orient <file>` before the first edit of a file you did not write. Read the users
      it lists with firm evidence.
    - `mcview --sequence <entry> --all` before extending an entry point. The branches a
      step-by-step reading skips are where a second copy of existing logic starts.
    - `mcview --exists <draft>` before writing a new function. Not for Rust until mcview fixes
      its false «does not exist» there.
    - `mcview --diff` against main before delivering. Nobody asks the dev to paste these
      outputs: the delivery reads the session's own calls and warns, and the lenses judge the diff.
    - Before reading an external source (store, GitHub, git, receipts, STATUS,
      `.pm-sessions.json`, notices) or deciding a flow fact, name its owner in
      `proyecto.toml` (`[hechos]`/`[fuentes]`). If it is not there, add it with its owner
      and justify it in the report. Never add a second reader: call the owner.

    Its results are structure, not execution: `DEAD_CANDIDATE` is a hypothesis and a duplicate is
    a shape. Neither one authorizes a change.

## Definition of Done

A ticket is not closed without all of these. The supervisor checks them one by one, not from memory:

1. The artifact exists at the declared path, and the supervisor opened it.
2. The tests pass with exit 0, or, on a trunk that is already red, exactly the listed known
   failures fail (`relay trinquete`, references/gates.md «A red trunk»). «The failures are
   someone else's» is never a close. The exact command is in the report, and the supervisor re-ran it.
3. Every pasted output matches the supervisor's re-run (rule 2).
4. The gates pass, and none of them changed without rule 4: la prefirma de `entregar` y la lente
   inverso sobre los commits del ticket no dejan ningún assert borrado sin clasificar; si
   `mergear` lo frena, solo el sello `mergear --candados-ok` (o la autorización del dueño) lo
   levanta, y cada assert queda justificado en el reporte.
5. No test of the form «the real output of case X passes».
6. The report is a pointer plus a short summary. The payload stays in the repo.
7. A verifier other than the dev approved the work. If the criterion is fully mechanical, a
   deterministic gate can replace the verifier. El veredicto que decide es la firma del PO
   (`aprobar`) sobre el head registrado; un `revisar <id> devuelve` vivo frena el merge y el
   texto libre «revisado» no cuenta.
8. The report ends with the logbook, the runtime's records show the session was one-shot, and the
   verdict (with the cause of any return) is recorded in the review and the ticket's row.
9. Whatever the ticket created outside the repo's tracked files is gone: worktrees, dev servers,
   ports, per-ticket build dirs (`.next-<ticket>`). Anything left alive on purpose is named in the
   report with its owner and when it goes. Throwaway worktrees remove themselves (`trap ... EXIT`). Los worktrees de dev administrados se retiran únicamente mediante el cierre verificado;
   el barrido genérico conserva sus entregas.
   Why: in the project this skill comes from, 14 worktrees of closed tickets held about 8 GB, and
   nothing said whose they were.
10. The full gate (build plus suite) passed on the **exact commit that closes the ticket**, in a
    clean checkout of that commit. A green run on an earlier commit, on a sibling commit, or on the
    working tree doesn't count. If the close needs one more commit (a missing helper, a re-pointed
    lock, a list entry), that commit gets its own green run before the row closes. A commit
    carries only files of its own ticket: an entry that points to another ticket's uncommitted
    file goes in with that file.
    Why: in the project this skill comes from, `main` went red three times in one day from closes
    verified on an earlier sha. A close removed a feature and left its lock pointing at it. A
    helper existed only in the working tree. A list named a migration whose file was never
    committed, and that stopped a deploy at its first step.

A `completed` status without an artifact is a **delivery failure**, not a success.

## Ceremonies

| Ceremony | What happens | When |
|---|---|---|
| Refinement | Split tickets into parts with `STOP` points where the human must decide | Before starting |
| Planning | Tickets, with lanes (`references/file-mode.md`) and dependencies | Start of a phase |
| Plan attack | Four blind attackers (figures, feasibility, logic and gates, scope) attack the plan; the supervisor re-verifies each finding, writes v2, and runs a second round if the design changed (`references/plan-attack.md`) | After planning, before any card is assigned, **only for complex work** |
| Daily | Board plus the dev's heartbeat or session log, `relay inbox check`, and `relay stale_worktrees` | When reporting to the human |
| Review | Supervisor verification and verdict | Each report |
| Retro | Count returns by cause from the reviews, check one-shot and outliers in the runtime's records, and add or remove one concrete rule | End of a phase |

## Metrics

- **First-pass yield**: tickets closed without a return. Count returns by cause:
  - **evidence** (the report was wrong);
  - **code** (the work was wrong);
  - **scope** (the ticket was wrong).

  Mostly evidence means fix the report format, not the dev. Mostly scope means fix the tickets.
- **Timeout waste**: runs killed by a time limit. It is the most expensive way to fail.
- **One-shot rate**: sessions with exactly one prompt, out of all dev sessions. The target is 100%.
- **Cost of returns**: minutes spent on returns compared with minutes spent on the original work,
  per ticket, from the runtime's records. A return that costs more than the work points at the
  report format.
- **Measure before blaming.** A diagnosis of slowness or failures cites the output of
  `relay rendimiento` or `relay metricas` and the source behind each figure: `eventos.db` for the
  flow, the gate logs for tests, and `tiempos.jsonl` for subcommands. Before trusting a source,
  check that tests cannot write to it. In agent-relay, test runs that launched the binary without
  their own `AGENT_RELAY_DIR` wrote to the machine's `tiempos.jsonl`: 5,307 `descartar` calls in
  three days, most of them tests.
- **Gate drift**: for each gate, its precision and recall on the hidden set, recorded with the
  code hash. Every gate decision is compared against that baseline.

## Index

| Path | What it holds |
|---|---|
| `references/file-mode.md` | `STATUS.md`, tickets, lanes, claims |
| `references/board-mode.md` | Running with a kanban tool that spawns agents |
| `references/evidence.md` | Report format and the supervisor's verification procedure |
| `references/gates.md` | Changing gates without overfitting, hidden sets, evaluators |
| `references/commands.md` | Lista generada de todos los comandos de `relay`, con su grupo (uso diario e internos) |
| `references/prompts.md` | Prompts for dev sessions and for returns |
| `references/test-speed.md` | Fast suites and single-run output |
| `references/test-health.md` | What a test is worth; suite review recipe |
| `references/closing.md` | Closing plan for an epic that keeps growing |
| `references/parent-focus.md` | The supervisor's own todo, ticket cap, children never mutate the board |
| `references/focus-log.md` | Focus files per project and epic: objectives and directives that survive compaction |
| `references/inbox.md` | One mailbox per role: when to write, and how reading is enforced and proven |
| `references/traceability.md` | One-shot sessions, logbook, measuring from the runtime's records |
| `references/plan-attack.md` | Blind adversarial review of a complex plan before execution |
| `references/lessons.md` | Field lessons, grouped by topic |
| `templates/` | `STATUS.md`, `TICKET.md`, `REVIEW.md`, `CLOSING-PLAN.md`, `PROMPT.md`, `FOCUS.md` |
| `relay check_report` | Extracts the `$ command` blocks of a report, flags edits, re-runs them |
| `relay trinquete` | Ratchet for a red trunk: only the known failures may fail, and their list only shrinks (DoD 2) |
| `scripts/hooks/pre-push` | Refuses a push whose commit does not build in a clean worktree |
| `relay control` | The auditor's read-only check of the last N minutes (references/lessons.md, «Supervision») |
| `relay archivar` | Archiva mensajes leídos y logs en el barrido. STATUS/focus solo con `--tableros` manual, sin editores activos |
| `relay focus` | Prints the supervisor's anchors (project and epic) for a session-start hook, flags what lets an objective drift |
| `relay inbox` | Sends, reads, acks and checks the role mailboxes; `pending --titulo/--sesion` for a per-turn hook (own mailbox only) |
| `scripts/opencode_inbox_smoke.sh` | One real model call proving the opencode inbox plugin still works |
| `relay dev_worktree` | Entrega por SHA, reubicación sobre main en el worktree del pedido y retiro de worktree/rama tras integración y gate del commit exacto |
| `relay stale_worktrees` | Lists worktrees a closed ticket left behind (removable, dirty, ahead, in use); `--reap` removes the stale ones, saving their work as `conserva/wt-<name>`, and stops idle agent postgres |
| `adapters/opencode/inbox.js` | Plugin: own unread mail in every session turn; wakes idle sessions on new mail; it launches no processes |
| `adapters/opencode/estado.js` | Plugin: reports the agent's own state (`working`/`idle`) through `relay borde` on the session events, only inside a relay launch |
| `relay wake` | Wakes an idle session on new mail, by hand (`relay wake <inbox> <buzón>`) or with `--pm`; the motor otherwise |
| `relay lanzar` | The launcher: starts queued dev sessions with `opencode run`, up to 10 per machine, and tells the supervisor when one fails |
| `adapters/opencode/guard.js` | Plugin: blocks sleep loops, `kill` of processes the session did not start, and git that touches others' work in the shared checkout (rule 12), and subagents posing as a mailbox role or as a dev |
| `references/hermes-kanban/` | Board mode with Hermes kanban |

## Historia

Hasta el 2026-12-19 el flujo tenía varios PMs, uno por línea de trabajo; desde entonces un solo
supervisor y la máquina de estados del motor llevan el proceso. Lo que cambió vive en las épicas y
los tickets de gestión, no en esta skill.
