---
name: agent-relay
description: "Agent Relay coordinates software delivery among dev agents, reviewers and a supervisor: tickets, isolated worktrees, commit verification, PR, automatic lens review and verified closing after the merge. Use it for development work that spans sessions or agents."
license: AGPL-3.0-only
metadata:
  version: 0.10.0
  tags: [agent-relay, supervisor, agents, verification, delegation, evaluation]
---

# Agent Relay — verified delivery with agents

A dev implements one task in its own worktree and delivers a commit with evidence. The **motor**
(the `relay` state machine) carries each pedido through its states: it launches the dev, registers
the PR, launches the lenses, enqueues the merge and arms rework when something comes back. The
**supervisor** (the PO: one persistent, harness-agnostic LLM session) writes the tickets, resolves
escalations and audits; it is never on the normal path. It presents changes to the owner, signs and
verifies the closing of preview, worktree and branch. The owner keeps the product and architecture
decisions. This skill is tool-agnostic: any coding agent.

## Commands of `relay`

<!-- >>> generado por `relay generar` desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS); no editar entre marcas. -->
- `relay resolve` — supervisor exit from an escalated order (native): <inbox> <pedido> approve | return "<motivo>" | discard "<motivo>"
- `relay inbox` — buzones (native): send|leer|ack|check
- `relay panel` — panel: live global view (native)
- `relay medir` — mailbox and post-merge red metrics (native): buzon|rojos-post-merge <gestion> [...]
- `relay rendimiento` — read-only snapshot of time and resource use (native): <gestion> [--dias N] [--desde FECHA] [--json]
- `relay presupuesto` — tokens per dev intento and per mailbox per day (read-only): <gestion> [--dias N] [--json]
- `relay metricas` — honest metrics of a management (native): <gestion> [--dias N] [--json]
- `relay check_report` — report evidence blocks (native): <report> [--run] [--only N...] [--mask REGEX...]
- `relay dist` — distribution (native): build|update|install
- `relay db` — read-only event database (native): pedido|ticket|pr|pendientes|esquema
- `relay wake` — manual wake (native): <inbox> <buzon> | --pm
- `relay skill_al_dia` — installed skill freshness (native): <buzon> [--forzar]
- `relay away` — away mode (native)
- `relay maqueta` — maqueta aprobar (native): aprobar <gestion> <archivo>
- `relay build` — dist alias (native)
- `relay config` — project config (native): show|env-cache|cache-arbol
- `relay dev_worktree` — native actions plus the native help
- `relay estado` — board readout (native): [INBOX|GESTION|PROYECTO] [--rol R] [--json]
- `relay focus` — focus (native)
- `relay install` — dist alias (native): [PROJECT]
- `relay status` — board (native)
- `relay trinquete` — ratchet (native)
- `relay update` — dist alias (native)
- `relay generar` — generated tree (native): [proyecto]
- `relay quien` — session mailbox (native): [cwd] [--sesion SID]
- `relay init` — create a management directory (native, idempotent, registers the pair): <gestion> [--repo DIR]
- `relay setup` — guided project setup (native): [project] [--yes] [--gate CMD] [--harness H] [--modelo M] [--gestion DIR] [--check] [--probar] [--demo] [--json]
- `relay registrar` — register this session (native): --rol <rol> [--harness H] [--sesion ID]
- `relay canal` — alarm channel to your phone or a command (native): telegram | comando -- <program> [args…] | probar | estado | quitar
<!-- <<< generado desde la definición de comandos del CLI (SKILL-COMANDOS-GENERADOS) -->

When each daily command runs, and what to do with its output, is «When to run what» below.
Every command, daily and internal, with its group, is in `references/commands.md`.

## The flow, end to end

One pedido, in order; the board row is derived at every step and nobody edits it by hand (the
derivation itself is in `references/operation.md`, «Ticket lifecycle»).

| # | Step | Who acts | Command or action | Closes with |
|---|---|---|---|---|
| 1 | Request | Supervisor (PO) writes the ticket and queues it; the motor launches the dev | `relay inbox lanzar <inbox> --ticket <ID> --prompt <path> --repo <app>` | `Lanzado`, then `Arrancado` when the dev session starts in its own worktree |
| 2 | Dev work | Dev (one fresh, one-shot session) | implements there, runs only the affected tests, commits only its own files | a commit ready to deliver |
| 3 | Delivery | Dev | `relay dev_worktree entregar <inbox> --pedido <ID> --commit <SHA>` | `Entregado` (the board derives `reported`), or a refusal naming the blocker |
| 4 | Gate | Motor, inside `entregar` | the affected selection over the dev commit; the full suite runs once, in `mergear`, over the merge commit | `ARevision`: a green gate over the exact delivered tree |
| 5 | Pull request | Motor | `relay dev_worktree registrar-pr --pedido` pushes the branch, opens the PR and registers its real head; the PO is notified | `PrAbierta` |
| 6 | Lenses | Motor launches one fresh lens session per lens and head; the lens writes the verdict | the lens writes ONE JSON verdict file at the exact path its prompt gives it — it never edits the head, never merges and never runs `revisar`; the motor records the file | `Revisado` per lens (`RevisionCaida`, with one motor retry, if a lens fell); the combined round then decides |
| 7 | Signature | Motor or supervisor (PO): when both deciding lenses approve a PR outside every `[firma]` zone and with no deleted assertions, the motor records `Approved` itself (`source: reviewers`); the supervisor signs the others; the owner decides escalations and authorizations (and signs by `/merge` where that applies) | motor automatic in that case, otherwise `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` | `Approved`; with the motor on, the signature enqueues the merge |
| 8 | Merge | Motor (merge row) | `relay dev_worktree mergear <inbox> (--pedido <ID> \| --pr <N>)` merges main into the PR (F), runs the full gate once over F and pushes F to main | `Mergeada` (after `EncoladaMerge`); a red gate or a conflict returns the PR |
| 9 | Close | Motor / supervisor | after the merge, `relay dev_worktree cerrar <inbox> --pedido <ID> --integrado <SHA> --sincronizar` verifies an idle session, the integrated delivery and a green gate on the current SHA, then removes preview, worktree and branch | `Cerrado`; the board row derives `closed` |

## If this happens, do this

Only failures here. The normal command for each moment is in «When to run what» below and is not
repeated in this table.

| If this happens | Do this |
|---|---|
| Delivery refused or red (`entregar` refuses, or the gate fails my commit) | Fix exactly the named blocker in the dev worktree, commit a new SHA and deliver again; never edit the report to fake a green. The same failure in several devs is not their code: the PO fixes the cause, merges `origin/main` in the worktree (`git -C <worktree> merge --no-edit origin/main`, never cherry-pick), notes the new SHA in the report and delivers from there |
| A lens returns the head | The motor records the lens JSON (`Revisado`); it sends its findings in one `[resultado]` notice and the supervisor decides: `revisar … devuelve` emits `Devuelto` and the motor arms the rework as a new one-shot dev; a new head discards the old verdicts. A live supervisor `revisar … devuelve` also brakes the merge until a new verdict replaces it |
| Conflict with main | A clean merge needs nothing: the merge row integrates main by itself. On conflict, run `relay dev_worktree reubicar <inbox> --pedido <ID>` in the pedido's own worktree, resolve there, `git add`, then repeat with `--continuar` (or `--abortar`); never cherry-pick, never a parallel branch |
| Deleted-assert locks (candados) brake the merge | Ask for the typed authorization, `relay inbox send <inbox> --pide candados-ok --ticket <ID> [--reemplazo <test::nombre>] "<motivo>"`; wait until the authorizing mailbox (or the owner, without `--reemplazo`) answers citing its `M-NNN`, then stamp the merge with `--candados-ok "<motivo>"`. Every deleted assert is justified in the report |
| Dev silent (no mail, no progress) | Do not poll it and do not wait on it: read `relay estado` and `relay db pedido <ID> --inbox <inbox>` — the last transition names the blocker. An idle session that must hear something gets `relay wake <inbox> <buzon>`; the supervisor acts only on the escalation |
| Dev dead (the session fell, `Caido`/`RevisionCaida` style) | The motor retries before round 3 (`Reintentado`, with its own base; never relaunch by hand) and escalates at round 3: the supervisor then resolves from `Escalated` with `relay resolve <inbox> <pedido> approve \| return "<motivo>" \| discard "<motivo>"`. If the fall is infrastructure, fix that cause first (row above) |
| No quota slot (sin cupo) | Leave the pedido queued: the launcher and the motor give each free slot to the oldest queued request (a lens uses the same queue and machine quota as a dev, never a dev's place). Never launch a dev by hand; `relay panel` shows who holds the slots |
| Waiting for the heavy / gate slot (espera de ranura) | Leave it in its row: up to `heavy_slots` heavy jobs run at once (the machine config's `[resources] heavy_slots` in `~/.agent-relay/config.toml` by default, else half the cores, at least 1), and the full suite runs once there — never run the suite by hand in the shared checkout, never poll with `sleep`, never raise a timeout to wait it out. The motor advances it when a slot frees; `relay panel` shows the gate row over its exact commit |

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

The lens never edits the head it reviews and never merges it, and it never runs
`relay dev_worktree revisar`: that command is the supervisor's, and a live
`revisar … devuelve` from the supervisor brakes the merge. The motor launches
one fresh lens session per lens and head; the lens writes its verdict as ONE
JSON file at the exact path its prompt gives it, and the motor records it.

| moment or question | action (no `relay` command) | what you get, and what to do with it |
|---|---|---|
| The head passes my lens | write one JSON verdict file at the prompt path: `{"pedido": …, "head_revisado": …, "lente": …, "veredicto": "ok", "hallazgos": []}` (the inverse lens adds its `candados` classification) | the motor reads the file and records `Revisado`; the combined round decides — this verdict never replaces the supervisor signature |
| The head fails my lens | same single JSON file, with `"veredicto": "devuelve"` and blocking findings (`archivo:línea` plus evidence) | the motor records it; the supervisor reads the findings and decides whether the order goes back. A fallen lens records `RevisionCaida` and the motor retries it once |

### Supervisor (PO)

| moment or question | run | what you get, and what to do with it |
|---|---|---|
| What needs me now? | `relay inbox check <inbox>` | the messages left unread in every mailbox; act on each one, then close it with the ack row below |
| I acted on a message | `relay inbox ack <inbox> <mailbox> M-N...` | marks it read after acting; an ack alone never closes an `[encargo]` commitment |
| Which authorizations are still waiting? | `relay estado --rol tecnica` | the pending authorizations list; an open request closes when its mailbox answers citing its `M-NNN` |
| Why is this pedido not advancing? | `relay db pedido <ID> --inbox <inbox>` | the read-only event timeline of the pedido; the last transition names the blocker (the board row itself is `relay estado`) |
| How do I launch a ticket? | `relay inbox lanzar <inbox> --ticket <ID> --prompt <path> --repo <app>` | queues the dev; the launcher starts it, never by hand |
| How do I approve a PR head? | `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` | the PO signature over the exact registered head; with the motor on, the signature enqueues the merge |
| How do I return a PR? | `relay dev_worktree revisar <id> devuelve --motivo "<motivo>" --causa <causa>` | a live return brakes the merge until a new verdict replaces it; for a text clash with main use `choque-pr`, which spends no round |
| An order escalated to me: approve, return or discard it | `relay resolve <inbox> <pedido> approve \| return "<motivo>" \| discard "<motivo>"` | emits `Approved`, `Devuelto` or `Descartado`; only from `Escalated`, never on the normal path |
| How do I get deleted asserts authorized (candados)? | `relay inbox send <inbox> --pide candados-ok --ticket <ID> [--reemplazo <test::nombre>] "<motivo>"` | the typed request; the type resolves the authorizing mailbox, and without `--reemplazo` it goes to the owner: wait for the answer citing its `M-NNN`, then stamp the merge as in Common chains |
| A delivery never integrates and has to go | `relay dev_worktree descartar <inbox> --pedido <ID> --causa <causa>` | discards the delivery with a cause from the closed list, instead of closing it |
| Merge an approved PR | `relay dev_worktree mergear <inbox> (--pedido <ID> \| --pr <N>)` | queues the merge on the merge row: it merges main into the PR, runs the full gate once over that merge and pushes it; a red returns the PR |
| How does a PR of my own enter? | `relay dev_worktree registrar-pr <inbox> --pedido-propio [--ticket <ID>] --pr <N> --sha <SHA>` | creates my own pedido without a dev (po mailbox only, branch outside `dev/*` and `pm/*`); from there it is the normal path: my signature (or the owner's `/merge`) plus the merge row above |
| My PR merged by hand: close it out | `relay dev_worktree cerrar <inbox> --pedido <ID> --integrado <SHA> --sincronizar` | verifies idle session, integrated delivery and a green gate on the current SHA before removing worktree and branch |
| A delivered pedido conflicts with main | `relay dev_worktree reubicar <inbox> --pedido <ID>` | merges `origin/main` in the pedido's own worktree; resolve there, `git add`, then repeat with `--continuar` (or `--abortar`). A clean merge needs none of this: the merge row integrates it |
| Did the new skill get installed? | `relay skill_al_dia <buzon>` | the installed-skill freshness verdict for that mailbox; after an away merge, `relay skill_al_dia <buzon> --forzar` installs it without waiting for the next merge |
| A session is idle and must hear about something | `relay wake <inbox> <buzon>` | manual wake: delivers the mailbox's pending notice and confirms the session turns busy (`--pm` lists or changes the registered sessions) |
| Post-merge reds since a date | `relay medir rojos-post-merge <gestion> --desde <FECHA>` | the post-merge red metrics of the management since that date (`--hasta`, `--json` available) |
| Mailbox load since a date | `relay medir buzon <gestion> --rol <rol> --desde <FECHA>` | unread and pending counts for that rol's mailbox (`--buzon <B>` instead of `--rol`) |
| Gate state in one line | `relay panel` | the live global view, including each gate's finished row over its exact commit |
| Re-run a report's pasted evidence myself | `relay check_report <report> --run` | exit 1 with the diff when a pasted output differs from re-running it, or a timeout |
| Start of session, after a compaction, before a verdict | `relay focus anchor <PATH> --epic <EPIC.md>` | prints the project and epic anchors; `relay focus check <FILE>` flags what lets an objective drift |
| I just edited `proyecto.toml` | `relay generar <app>` | regenerates the derived tree (including the command block above); commit it together with `proyecto.toml` |
| Is the build cache declared and applied? | `relay config cache-arbol <app>` | names what is missing per tree; `relay config cache-arbol --aplicar <app> [tree]` adds it |
| How do alarms reach my own command (e.g. a notifier)? | `relay canal comando -- <program> [args…]` | writes the whole `~/.agent-relay/canal.toml` (its own file, serialized with `toml` and preserving `excluir`; `config.toml` is never touched); `relay canal probar` sends the test text on stdin and exits non-zero if the command fails, is missing or overruns 20 s; `relay canal estado` shows the canal, last send and last error; `relay canal quitar` deletes `canal.toml`; configuring or removing clears the last error |
| Is the owner's absence window open? Can an urgent PR merge? | `relay away status <inbox>` | the window state; merging is `relay away merge <inbox> --pr <N>`, only for a `<po>/*` branch with the window open and every check green |
| Did the owner approve the mockup this ticket declares (`**Maqueta:** maquetas/<file>.html` in its header)? | `relay maqueta aprobar <gestion> maquetas/<file>.html` | owner only, from his own terminal (agent sessions are blocked, like `relay away on`); records the file's SHA-256 as an event. Only an existing, approved, unchanged mockup lets such a ticket launch — anything else refuses it naming this command — and the approved route travels in the dev's prompt |
| Create a management directory | `relay init <gestion>` | creates it, idempotent |
| Set up a fresh project end to end | `relay setup <proyecto>` | checks the requirements (naming each fix), creates the management and the minimal config, generates, installs entries and the motor, registers the PO from inside an agent session and ends with the session gate; repeatable; in an interactive terminal it asks at the end whether to commit only the files it wrote and push them (only a typed «sí», never forced — a file already changed before setup is excluded and named separately, a detached `HEAD` commits nothing and only lists the files, and a failed push stays local with git's reason and the commands printed to open a pull request from a new branch pushed without forcing, via `gh pr create` against the remote's default branch), and with `--yes` or no terminal it only lists them; `--yes` takes every default. Agent route: install per system, then `relay setup --yes` → `relay setup --check` (fix the first pending row, repeat) → `relay setup --probar` → `relay setup --demo` (ask the person first: it opens a real PR and spends model quota; `--yes --demo` only after their «sí»), done when the demo prints the example ticket's PR link and the motor carries it to `main` — full text in [README Quick start](README.md#quick-start); stop at a `human` row and ask for exactly that step |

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
| Ship a new relay | push a version tag | `.github/workflows/release.yml` packages each platform with `relay dist build` (alias `relay build`) and publishes the release; it becomes `latest`, the one `relay update` installs, only once its macOS package is up (no macOS runner: `gh run rerun <run> --failed`); before tagging, rehearse with `gh workflow run release.yml --ref <branch>`: it builds and packages every platform and installs the Linux and Windows packages with the real installers, and it never publishes |

### Common chains

1. **Correct a returned delivery.** Commit the fix in the dev worktree → `relay dev_worktree entregar <inbox> --pedido <ID> --commit <SHA>` → the motor registers the PR (`PrAbierta`) → the motor launches the lenses, each writes its ONE JSON verdict file at the path its prompt gives it and the motor records `Revisado` → `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` → `relay dev_worktree mergear <inbox> --pedido <ID>`. If the return came from a conflict with main, run `relay dev_worktree reubicar <inbox> --pedido <ID>` (and `--continuar`) before re-delivering.
2. **Enter a PR of my own (PO).** `relay dev_worktree registrar-pr <inbox> --pedido-propio --pr <N> --sha <SHA>` → my signature with `relay dev_worktree aprobar <inbox> --pr <N> --sha <SHA>` → `relay dev_worktree mergear <inbox> --pr <N>` → the motor closes it once it is in main and wakes you with an `[aviso]`: never poll for it. If the close failed, `relay dev_worktree cerrar <inbox> --pedido <ID> --integrado <SHA> --sincronizar`.
3. **Authorize deleted asserts.** `relay inbox send <inbox> --pide candados-ok --ticket <ID> "<motivo>"` → the authorizing mailbox answers citing its `M-NNN` → stamp the merge with `relay dev_worktree mergear <inbox> --pr <N> --candados-ok "<motivo>"`.
4. **Resolve an escalated pedido.** `relay inbox check <inbox>` and `relay estado --rol tecnica` to see what waits → `relay db pedido <ID> --inbox <inbox>` to read why it stopped → `relay resolve <inbox> <pedido> approve`, `return "<motivo>"` or `discard "<motivo>"`.

## The thirteen rules, in one line each

Full text in `references/rules.md`; each rule there points at its detail reference.

1. **Evidence is literal** — exact `$ command` and output, no invented times.
2. **The gate verifies; nobody re-runs the suite** — and the PO signature, not a free-text "reviewed", decides.
3. **False or unverifiable data means returned**, even if the code is right.
4. **Gates do not overfit** — owner's OK, a test that must still fail, and a hidden evaluation set.
5. **Prompts have an addressee and stand alone** — every prompt starts `TO: <agent>`.
6. **Fast, single-run tests** — affected modules only; the full suite belongs to the gate.
7. **Finish on purpose** — when tickets outgrow closings, freeze everything else behind a closing plan.
8. **One-shot devs, strictly** — one session, one task, then it stops.
9. **Every task is traced** — a logbook of at most 10 lines, without times; numbers come from the runtime.
10. **The objective survives the context** — project and epic anchors, one writer (the supervisor).
11. **The team talks through mailboxes** — and a commitment closes with the act, never with an ack.
12. **One temporary worktree per task** — only `mergear` enters main; the shared checkout belongs to nobody.
13. **Orient before touching code** — ask a structural tool (`mcview`) what is already there, name every external fact's owner in `proyecto.toml`.

## References

- `references/rules.md` — the thirteen rules in full; `references/operation.md` — roles, board lifecycle, project config, definition of done, ceremonies, metrics, new-team pointer to the README quick start, index and history.
- Flow detail: `references/file-mode.md`.
- Evidence, gates and tests: `references/evidence.md`, `references/gates.md`, `references/test-speed.md`, `references/test-health.md`.
- Coordination: `references/inbox.md`, `references/prompts.md`, `references/traceability.md`, `references/focus-log.md`, `references/parent-focus.md`, `references/plan-attack.md`, `references/closing.md`, `references/lessons.md`, `references/pr-preview.md`.
