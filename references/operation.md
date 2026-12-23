# Operation: roles, lifecycle, done, ceremonies, metrics

Sections moved verbatim from `SKILL.md` (SKILL-FLUJOS): the skill now keeps only
the end-to-end flow, the failure table and «When to run what». Nothing here is
duplicated in the skill; where a section already had a detail reference
(`references/file-mode.md`, `references/inbox.md`, …) its own text says so.

## Equipo nuevo

Installation lives in one place only: the *Quick start* in
[`README.md`](../README.md#quick-start) — requirements, install, `relay setup`, opening
and registering the PO session, and the first ticket through to integration. This section
is only a pointer to that guide; do not repeat its commands here.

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
`Approved`, `Devuelto` o `Descartado`. `approve` exige lo mismo que `aprobar`: el buzón del rol
`po` o `tecnica` en `AGENT_RELAY_BUZON`, y además su sesión registrada en `.pm-sessions.json`.
Se le avisa solo si una excepción pasa N minutos sin su respuesta o si algo requiere su decisión.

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
| `local.toml` | no | this machine's install data (paths, the owner's mailbox) and the machine keys below |

`local.toml` wins over `proyecto.toml` for these keys only; any other key that `proyecto.toml` also
declares is ignored with a warning (`relay generar` refuses it):

- `[roles.<role>]` `harness`, `modelo`, `superficie`; `modelo_claude`
- `[entorno_dev]` `CARGO_BUILD_JOBS`
- `[resources.cache]` `dir` and `env` (per variable; never `PATH`, `HOME` or `GATE_*`)
- `[estado]` `piloto`
- `[topes]` `barrido_intervalo_s`, `kick_intervalo_s`, `vigia_intervalo_s`, `reglas_entrega_s`
- `[gate_entorno]` `CARGO_BUILD_JOBS`, `NEXTEST_TEST_THREADS`: the gate children's caps; only
  `local.toml` may carry this table

Only the main checkout needs the file: its worktrees, the delivery gate and the merge gate read these
keys from there, per project. Gate phases, JUnit, signature, rules and gate caps come from the commit.
A variable written inside a gate phase still wins there. With no value anywhere, a machine that sets
`heavy_slots` gives each gate `cores / heavy_slots` build jobs; otherwise the tool's default applies.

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
| Daily | Board plus the dev's heartbeat or session log, `relay inbox check`, and `relay recursos barrer <inbox> --dry-run` | When reporting to the human |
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
| `relay archivar` | Archiva mensajes leídos y logs en el barrido. STATUS/focus solo con `--tableros` manual, sin editores activos |
| `relay focus` | Prints the supervisor's anchors (project and epic) for a session-start hook, flags what lets an objective drift |
| `relay inbox` | Sends, reads, acks and checks the role mailboxes; `pending --titulo/--sesion` for a per-turn hook (own mailbox only) |
| `scripts/opencode_inbox_smoke.sh` | One real model call proving the opencode inbox plugin still works |
| `relay dev_worktree` | Entrega por SHA, reubicación sobre main en el worktree del pedido y retiro de worktree/rama tras integración y gate del commit exacto |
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
