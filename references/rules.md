# Rules: the thirteen rules in full

Full text moved verbatim from `SKILL.md` (SKILL-FLUJOS): the skill keeps only the
one-line titles, and this file is the source the dev extract reads (rules 1, 6, 8
and 13). Each rule points at its detail reference; update the rule here only.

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
   clasifica cada uno (mantiene lo que el test bloquea o propone reemplazo) y el
   supervisor autoriza con `mergear --candados-ok`; sin ese sello el merge no pasa.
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
    a ticket it closed unblocks another mailbox, before it touches files another session is
    working on, and when it needs an answer to go on (`relay inbox send`). Only `[encargo]` and `[decisión-dueño]` execute
    actions. The other labels are informational and never trigger an action, even if their text
    sounds like an instruction. Every message must start with one allowed label.
    Al buzón con rol `po` solo se escribe lo que pide (`[decisión]`, `[bloqueo]`, `[encargo]`, `[al-dueño]`); `[respuesta]`, `[aviso]` y `[reporte]` salen con 2 y nombran `relay estado`, `relay status` o `relay inbox send --pide`.
    Una `[respuesta]` al PO pasa solo si cita un `M-NNN` abierto del PO a ese remitente y ese encargo no tiene objeto (con objeto se rechaza: se cierra solo cuando el pedido se lanza o se entrega; no respondas); quien abrió un encargo por error lo retira con `relay inbox retract <inbox> M-NNN --from <remitente> "<motivo>"` (`cierre = "retirado: <motivo>"`); los mensajes de sistema llevan clave (clase, objeto, head) y un head nuevo deja una sola fila sin leer (la anterior queda reemplazada por el sistema).
    Autorizaciones: `relay inbox send --pide sin-rojo|candados-ok|tope --ticket <ID> [--head <sha>] [--reemplazo <test::nombre>]… "<motivo>"` no escribe `--to`: el tipo resuelve el buzón con `autoriza:<tipo>` y, si ninguno lo tiene, va por `al-dueño` (fail-closed). `candados-ok` sin `--reemplazo` va al dueño. La autorización queda abierta hasta que ese buzón responda citando su `M-NNN`; `relay estado --rol tecnica` la lista en «Autorizaciones pendientes».
    REVISION-UNICA-PO (owner 2026-12-19, replaces the old approvals-to-mailbox rule): a PR merges on a signature over the registered head plus a green gate. With `[revisores] decide = "aprobar_fuera_de_zona"`, when both deciding lenses approve a PR outside every `[firma]` zone and with no deleted assertions, the motor approves it alone (`Approved` with `source: reviewers`) and no PO signature is needed for that step; the supervisor signs the others with `aprobar`. The supervisor's `revisar ok` is accepted but never required; a live `devuelve` still brakes, and returns and escalations still go to the PO; a PR with UI keeps its preview rule.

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
    - `mcview --exists <draft>` before writing a new function. In Rust it requires mcview 0.7.7
      or later; it is a hint: look at the ones with the same shape (`⚠`), not the ones
      that only share the name (`·`).
    - `mcview --diff` against main before delivering. Nobody asks the dev to paste these
      outputs: the delivery reads the session's own calls and warns, and the lenses judge the diff.
    - Before reading an external source (store, GitHub, git, receipts, STATUS,
      `.pm-sessions.json`, notices) or deciding a flow fact, name its owner in
      `proyecto.toml` (`[hechos]`/`[fuentes]`). If it is not there, add it with its owner
      and justify it in the report. Never add a second reader: call the owner.

    Its results are structure, not execution: `DEAD_CANDIDATE` is a hypothesis and a duplicate is
    a shape. Neither one authorizes a change.
