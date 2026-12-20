# Prompts for dev sessions

The dev does not see the supervisor's conversation. If something is not in the prompt or in a file the
prompt points to, the dev does not know it.

## Rules

1. **First line: `TO: <agent>`.** With several agents and terminals open, a prompt without an
   addressee ends up with the wrong agent. This happened once, and the agent did work in another
   lane.
   For a dev prompt queued with `relay inbox lanzar`, the launcher writes `TO: dev-<ticket>` itself
   when the file lacks it.
2. **Assume a brand-new session.** Don't write «as we discussed» or «continue». Give the ticket
   path and the files to read first.
3. **Use the paths the agent sees.** If the agent runs in a container, give container paths, or
   give both and say which is which.
4. **Include the shared rules, or point to them.** Evidence (`evidence.md`), speed
   (`test-speed.md`), and gates (`gates.md`). A pointer is fine only if the file is short and the
   prompt says «read it before starting».
5. **Say what is forbidden**:
   - lanes the agent must not touch;
   - hidden sets it must not read;
   - commits, overrides, and model or settings changes;
   - publishing.
   The dev touches what the task needs, names every path the ticket did not
   ask for under `## Decisiones fuera del ticket` with one line saying why,
   and runs the tests of what it touched. Scope is judged by the ticket's
   criteria; only a design or scope decision stops the dev.
6. **Say where to stop.** Give the ticket part and the STOP point. Say what to do if a gate change
   seems necessary: stop and report.
7. **Say how to report.** Give the report path and the `relay dev_worktree entregar` command.
   Before it, the dev runs `entregar --revisar` until it answers `listo-para-entregar` (every
   delivery rule at once: clean tree, report cites the SHA, boundary, prefirma), and once,
   as closing verification, the gate's own selection over its commit
   (the project's `gate_entrega` commands with `GATE_BASE=origin/main GATE_HEAD=HEAD`): it runs the
   callers of what changed, not only the touched modules. Ask for the logbook (`traceability.md`).
   Why (2026-12-05): four devs finished and stopped on the first rule `entregar` rejected, and two
   more broke 14 and 20 tests of callers they never ran; each cost a relaunch.
8. **Say that the session is one-shot.** One task, then stop. Any other request in that session
   gets the answer «new session». Don't send follow-up questions to a session that has already
   reported. Put them in the next task's prompt.

9. **End with the close block of the template, always.** Deliverable at an exact path, the epic's
   commit rule, report, and `relay dev_worktree entregar`, which registers the delivery on accept: the
   dev sends no `[listo]` by hand (the mailbox rejects it). The board row is
   derived; the dev does not edit it. It is the same when the
   deliverable is a plan or a ticket and not code. Why: on 2026-11-03 the prompts for R-37 and
   R-38 asked only for a ticket file. Both devs wrote it (19:10 and 19:59), but none set a row or
   wrote to its mailbox. The supervisor looked in the worktrees and the commits, found nothing, and launched
   the same work two more times. Before relaunching, the supervisor opens the declared path (Definition of
   Done, item 1).

10. **Ask for the criteria table and sign against it.** The prompt hands the dev the ticket's
    point list (every numbered `Qué hacer` / `What to do` item, every `Criterio de cierre` /
    `Close` / `Done when` bullet) and demands
    a `## Criterios` section in the report: one row per point,
    `point | what implements it (file::symbol) | covering test (file::name)`, or
    `fuera: <reason>` for a point deliberately left out. `entregar` refuses a missing row or a
    cited file/test that is not in the delivered commit. The supervisor signs with `revisar ok`
    against that table: `fuera:` rows and cited tests first, before any other evidence.

Template: `templates/PROMPT.md`.

## Canonical one-liners (LECTURA-ACOTADA)

The wording below is canonical: the launcher (`relay-engine` close block)
renders it verbatim, and no prompt, template, or doc copies it. The code
enforces what the line says (`relay lectura decidir` in every harness's
pre-tool hook).

- Bounded read:

```
Busca primero con `grep -n`, mcview o codegraph, y lee solo el rango que necesites (`offset`/`limit`).
```

## Lanzamiento vía servicio (CAL-25, D-278) — reemplaza `subagent` para devs

El supervisor no espera al dev en la herramienta `subagent` (33 % del tiempo de espera bloqueado, 2026-11-03).
En su lugar:

1. Escribe el prompt del dev en `epic-*/prompts/<ticket>-dev.md` (como antes).
2. Encola el pedido sin bloquearse: `relay inbox lanzar inbox/ --ticket CAL-n --prompt <ruta> --repo <aplicación>`.
   Esto crea `inbox/.lanzar/<id>.json` y vuelve al instante con el id de la petición. Si el mismo ticket ya está en cola, tomado (`.claim`) o con dev vivo, `lanzar` rechaza el segundo pedido y dice `en cola, no reintentes, mira inbox/.lanzar/log` (candado D-285). No toques `inbox/.lanzar/` a mano (rm/mv/cp): deja que el lanzador lo gestione.
3. El lanzador del binario `relay` toma `inbox/.lanzar/` (al encolar y en cada pasada del motor)
   y arranca al dev en el harness del proyecto (`[roles.dev] harness` en `.agent-relay/proyecto.toml`),
   en un worktree temporal propio desde main que ya compila con la caché del proyecto. El supervisor no
   queda esperando ni corre el lanzador a mano.
4. El dev entrega un commit mediante `relay dev_worktree entregar`; el motor registra la PR y la firma
   del PO decide el merge. El PO presenta localhost y los cambios al dueño; tras su merge apaga el preview
   y ejecuta el gate integrado y el cierre con
   `relay dev_worktree cerrar --integrado <SHA>` (flujo completo en `file-mode.md`).
   El dev sigue siendo one-shot con `TO:` y una sola tarea; al terminar escribe su reporte, lo
   registra con `relay dev_worktree entregar`. No envía `[listo]`
   a mano: la guarda del buzón lo rechaza.
   `relay wake` despierta al supervisor.

`subagent` para devs queda **reemplazado** por este flujo. Tampoco se usa para crear al supervisor:
el PO mantiene su sesión principal. Un análisis auxiliar acotado no asume un rol ni un buzón.

## Return prompts

A return goes to a **new session**, never to the session that produced the false data. That
session's context still holds the reasoning that led to the problem.

The return prompt:

- starts with `TO: <agent>`;
- points to the ticket, the original report, and the review;
- lists **only** the findings to fix (E1, E2, ...), each with the expected evidence;
- never includes a cherry-pick step: a `--retry` without a PR already starts at the previous
  attempt's head (delivered SHA, else its `dev/<id>` tip), even against main;
- says whether the code may change. Usually it must not: «the code is approved, only the evidence
  is returned»;
- asks for the corrected sections to be appended or replaced in the same report file.

A mechanical return (green gate, `fmt`/`clippy` red) is not a new dev: the motor runs the
`[retoque]` commands and re-delivers the same attempt (`ROJO-MERGE-A-DEV`, `REWORK-POR-MOTOR`),
or the delivery is completed from the attempt's worktree with `relay dev_worktree entregar`.
Only `--no-mecanico "<reason>"` relaunches a dev anyway, and the reason is recorded.
