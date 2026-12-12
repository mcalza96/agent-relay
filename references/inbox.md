# Inbox: PMs tell each other, and the reading is proven

El PO y el técnico son un solo rol (lo ocupa la sesión de claude) con un solo buzón,
que resuelve `relay roles`: lo que antes iba al PO y lo que va a claude llega
al mismo lugar. Los PMs escriben directo a claude para todo lo técnico y de prioridad.
`relay estado <gestión> --rol <rol>` consulta firmas, decisiones y salud sin despertar a nadie (ESTADO-POR-ROL).

With several PMs, most of what one needs from another is short and dated: «SIM-26 closed in
53577e73, SIM-29 is unblocked», «I'm starting on `_feed/Tarjetas.tsx`, don't touch it until
SIM-27 closes». When that message goes through the human, it waits until the human copies it, and
nothing shows whether the other PM read it.

## The mailbox

- One file per PM: `inbox/<PM>.md`, named like the `TO:` of that PM's prompts (`PM-ui`, `PM-ui-2`).
- **`inbox/` is live state, not history: put it in `.gitignore`.** Versioned, the mailboxes were
  always dirty, so devs saw «someone else's changes» and stashed them, and a `reset` or `checkout`
  wiped them (2026-11-04). The archive below is the history.
- `relay inbox send inbox/ --to PM-ui --from PM-ui-2 "<message>"` appends a row with an id
  (`M-<n>`), the sender, the time, and `unread`. Writes are locked: PMs send at the same time.
- A message is a pointer plus one or two sentences: the hash, the ticket, the file. Anything longer
  goes in a file the message names.
- Only `send` and `ack` write the file. Nobody edits a row by hand.
- **Every message starts with its kind** (`inbox.ETIQUETAS`, validadas al enviar). `[decision]`
  se acepta como alias de `[encargo]`. La clasificación única vive en `inbox.despierta`.

  | Etiqueta | ¿Despierta? | Para qué |
  |---|---:|---|
  | `[encargo]` (`[decision]`), `[bloqueo]` | sí | hacer y responder con el resultado (commit, fila o ruta); si no se puede, `[bloqueo]`. `ack` o `recibido` no cuenta. |
  | `[decisión-dueño]`, `[al-dueño]` | sí | pide una decisión al dueño o a su asistente. |
  | `[listo]`, `[técnica]`, `[aceptación]`, `[oportunidades]` | sí | entregan un resultado que el destinatario debe continuar. |
  | `[aviso]`, `[respuesta]`, `[reporte]` | no | constancia (cerrado, lanzado, corregido). |

  - AVISOS-SOLO-CON-ACCION: cada oportunidad llega a su dueño como `[encargo]` con clave
    `(hecho, objeto, head)`, no en un `[oportunidades]` al PO. Si el PM no lo lee a tiempo,
    el ítem escala al PO una sola vez. `[oportunidades]` queda para lo que pide decisión del PO.
  - Un `[bloqueo]` de PM al PO sin `?` («¿…?» o «dime cuál») se entrega igual, pero como
    `[aviso] reclasificado: sin pregunta`: no pide respuesta y no cuenta como obligación.
  - OBLIGATIONS-ONE-STORE: an obligation is a row in `inbox/.relay/eventos.db`, opened by
    `relay inbox send` itself. It opens for an `[encargo]` to a PM, any `[bloqueo]` from a
    person (dev, PM, PO), and a PM's `[decisión]` to the PO. The PO's `[decisión]` to a PM is a
    directive and opens nothing. A `dev-<TICKET>` sender implies `--objeto ticket:<TICKET>`.
    It closes with `--re M-NNN` from whoever owes it (never a `[respuesta]` to the PO on
    an encargo with an object: refused, it closes alone when the request is launched or
    delivered), by itself when its object moves
    (ticket relaunched, delivered or discarded; PR re-registered or closed), or when its
    own sender withdraws it (`relay inbox retract <inbox> M-NNN --from <sender> "<reason>"`,
    `cierre = "retirado: <reason>"`; someone else's row never closes). Open rows are
    reminded after 30 min and escalated after 60. The technical role's own open rows go to
    the owner as `[al-dueño]`. No pattern over the mailbox text decides what is pending.

  - Un `[aviso]` con imperativo en las primeras palabras (`haz`, `avanza`, `pide`, `corrige`,
    `lanza`, `revisa`, `cierra`) **sí despierta**: la skill ya dice que se trata como encargo.
    Si pides acción, etiqueta `[encargo]` directamente.
  - Cualquier etiqueta nueva que no esté en la tabla **despierta** (fail-closed): nunca detiene
    el flujo por un nombre que aún no se conoce.
  - Los informativos no se pierden: el aviso del próximo despertar real trae **su texto** (no
    solo sus ids), y el hook dice «ya en tu historial; `ack` tras actuar» para los ya entregados.

## Clases de mensaje de sistema (RUTEO-POR-CLASE)

Ningún emisor elige buzón: declara una clase y `relay ruteo` decide el destino
con `roles.buzon_de_rol` (o el recibo del pedido para el PM de la línea). Esa tabla
es la única fuente; aquí solo se documenta. Todo mensaje así lleva al final la
marca `{clase:<clase>}` para poder medir el buzón por clase.

| Clase | Destino | Modo |
|---|---|---|
| `firma` | los roles que firman esa PR (`aprobaciones.politica`) | `buzon-despierta` |
| `autorizacion` | rol `tecnica` | `buzon-despierta` |
| `decision` | rol `po` | `buzon-despierta` |
| `al-dueno` | asistente del dueño | `buzon-despierta` |
| `tecnico` | PM de la línea | `buzon-despierta` |
| `resultado` | PM de la línea | `buzon-silencioso` |
| `estado` | rol `po` | `buzon-silencioso` |

Los modos son `buzon-despierta`, `buzon-silencioso` y `consultable` (reservado:
ESTADO-NO-ES-MENSAJE pasa `estado` a `consultable`). Sin destinatario resoluble,
`ruteo.enviar` no descarta: envía por `al-dueno` y lo dice en el texto. Un hecho
que toca dos roles en el mismo buzón escribe una sola fila. `inbox.send` exige
clase cuando el remitente está en `inbox.SISTEMA`; la CLI de un agente no cambia.

## The mailbox stays short

The sweep runs `relay archivar` (D-283). Read rows older than 48 hours move to
`inbox/archivo/<mailbox>-AAAA-MM.md`; unread rows never move. `send` numbers past the highest id
of the live file and of the mailbox's archive files, so an id is never handed out twice, even after
a restore. Lines of `.wakes.log` older than 7 days move to `inbox/archivo/wakes-AAAA-MM.log`.
El archivado manual de tableros mueve filas `closed` a `STATUS-archivo.md`, conserva las cinco
más recientes y mueve directivas `executed`/`superseded` debajo de `## Archived`.
STATUS y focus se compactan solo manualmente con `relay archivar <repo> --tableros`, sin editores activos. El barrido no los reescribe (decisión del dueño, 2026-11-06).

It moves and never deletes; whoever commits a `STATUS.md` or focus file commits its archive too.

## When a PM writes

- **On closing a ticket that unblocks another lane:** to that lane's PM, with the hash.
- **Before touching files of another lane:** first check the board for that lane's work in
  progress; if it is free, tell its PM which files and why, before starting.
- **When it needs an answer from another PM to go on:** the question, and what waits on it.
- A decision that belongs to the PO goes to the PO, not to another PM.

## Questions to the owner go to its assistant

- A question to the owner goes with `[al-dueño]`, from anyone to anyone. Prose
  «escalated to the owner» inside another label reaches nobody: the chokepoint
  is the label.
- `[al-dueño]` is always delivered to the assistant's mailbox, like
  `[decisión-dueño]`: the assistant asks and comes back with `[decisión-dueño]`.
- The assistant's mailbox is `asistente_dueno = "<mailbox>"` in `.agent-relay/local.toml`,
  read as the other keys; without it the default is the buzón declared for the
  `po` role (`claude` in today's config), so nothing breaks. The code never
  falls back to the technical buzón.
- `check` warns the assistant when an `[al-dueño]` goes more than 10 min
  (`al_dueno_min` in `umbrales.json`) without a `[decisión-dueño]` citing its
  M-NNN. One notice per message.
- When the assistant wakes on an `[al-dueño]`, the wake carries the explicit
  instruction: take the question to the owner now through its harness direct
  channel, with the M-NNN and the options. The core only sets the priority and
  the text; the concrete channel is set by the assistant's harness adapter.

## Buzón técnico propio (TECNICA-BUZON-PROPIO)

El dueño separó solo las PR sin UI: las firma la sesión técnica sola; las PR con
UI siguen con doble firma; el asistente del dueño sigue siendo el buzón del PO.

- Se declara en la config de la **gestión**, junto a los otros buzones de rol:

  ```toml
  [roles.po]
  buzon = "claude"
  [roles.tecnica]
  buzon = "tecnica"
  ```

  Sin declarar `tecnica` rige el buzón histórico (`claude`): la config de hoy no
  cambia. El harness/modelo de la sesión técnica se declara en la config del
  proyecto (`[roles.tecnica]`), como hasta ahora; el núcleo no nombra harness ni
  modelo.
- Un buzón declarado para un rol con sesión (`po`, `tecnica`) cuenta como
  gestionado (`pm_sessions.managed` → `roles.es_buzon_gestionado`): se despierta,
  recibe `skill_al_dia` y participa en el reparto por clase. `roles.es_pm` NO
  cambia de significado: un buzón técnico no es PM, no lanza ni recibe tickets.
- `ruteo.enviar` con clase `firma` entrega a los buzones de
  `aprobaciones.politica`: sin UI solo a `tecnica`; con UI a `po` y `tecnica`.
  La constancia al PO sin UI es clase `estado` (`consultable`): no escribe fila
  en su buzón ni lo despierta.
- Línea base antes/después del paso operativo, solo lectura:
  `relay medir rojos-post-merge <gestion> --desde AAAA-MM-DD [--hasta AAAA-MM-DD]`.
  Cuenta por día las PRs con firma, cuántas con UI y sin UI (según quién firmó) y
  los gates con `rojo_heredado`. Más de 1 rojo heredado atribuible a una firma
  solo técnica en 7 días hace volver a la doble firma (decisión del dueño).
- El paso operativo (declarar `tecnica = "<buzón>"` y levantar la sesión) lo hace
  el PO después del merge; el dev no toca la gestión.

## Devs and PMs never ask the human with a question tool

No dev and no PM uses a human-question tool (`question` in opencode,
`AskUserQuestion` in Claude Code, or the harness equivalent): they ask by
mailbox. A dev writes `relay inbox send <inbox> --to <its PM> --from
dev-<ticket> "[bloqueo] <question>"` and ends the turn; the PM answers by
mailbox and the wake wakes it. A PM does the same toward the PO. Waiting for a
long command is not a question either: it already runs in the background
(`background: true`) and the harness notifies the session when it finishes.
The opencode adapter enforces it (`guard.js`: `question` blocked in dev and PM
sessions, identified by dev worktree or `AGENT_RELAY_BUZON` —
never by session title; PO and interactive owner sessions pass).

## When a PM does not write

Every message to the PO costs a PO turn, and one turn of the PO reads the context of the whole
project. On 2026-11-03 the PO got 196 messages from PMs in 24 hours and 25 wakes in half an hour,
and nearly all of them were status echoes (D-282).

- **No acknowledgements.** «Recibido», «M-65 ya aplicado», «ya estaba cerrada»: the `ack` already
  records that the message was read. Acting on a message needs no reply unless the act blocks or
  needs a decision.
- **No status in the mailbox.** A ticket that closed, launched or went back is a row in `STATUS.md`,
  which the PO reads. The mailbox says only what the board cannot: a block, a question, a hand-off
  to another lane.
- **No corrections of your own message.** Send the right one once; if you must correct, the new
  message says so in its first words and is an aviso.
- **One message per turn to the same addressee.** Several things go in one message.

## Reading is enforced, not hoped for

1. **Every PM turn starts with its own pending line, never other mailboxes'.** A hook prints
   `inbox.py pending inbox/ --titulo <PM> --sesion <id>` (o `hook`, que lee `AGENT_RELAY_BUZON`), una línea
   en segunda persona para el buzón propio cuando tiene no leídos y nada en cualquier otro
   caso: sin identidad conocida, con el buzón al día o con un buzón que no existe, no imprime
   nada. Los buzones ajenos atrasados ya los vigilan `wake.py` y el barrido con avisos
   dirigidos al PO; el aviso general sobra.
   - **opencode:** run `relay install <project>`. This writes minimal plugin and Python entrypoints, never copies implementations. They load `~/.agents/skills/scrum-kanban-agents` (or `SCRUM_SKILL`). Keep one skill installation; other agent directories link to it. Use `--replace` only after comparing old copies; use `--check` as the regression gate. Management repositories hold tickets and evidence, not adapter copies.
     It appends the line to the message right before the model call, passing the
     session title as `--titulo` and the session id as `--sesion`. En proyectos migrados,
     PO y PM reciben la línea solo en el ID registrado para ese buzón. Para migrar, consultar
     o reemplazar sesiones, ver [el adaptador OpenCode](../adapters/opencode.md).
     The line is not
     stored in the session, and sessions with a parent (one-shot devs) never get it. After every
     `opencode upgrade`, run `scripts/opencode_inbox_smoke.sh`: the plugin API it relies on is not
     documented, and the script makes one real model call to prove the line still arrives.
   - **Claude Code:** `AGENT_RELAY_BUZON=<PM> relay inbox hook "$CLAUDE_PROJECT_DIR/inbox"` on
     `UserPromptSubmit`.
   - **Any other runtime:** the PM's system prompt orders running `inbox.py pending --titulo <PM>`
     at the start
     of every turn.
2. **La línea te habla a ti: lee antes que nada:** `inbox.py read inbox/ <PM>`.
3. **It acks after acting, not after reading:** `inbox.py ack inbox/ <PM> M-3`. The ack is the
   proof. A sender that depends on a message checks its row before assuming it was received.
4. **`inbox.py check inbox/ --max-hours 4` flags messages left unread.** The PO or any PM runs it
   at the daily; a flag means a PM that is not running or not looking.

## A message wakes an idle PM

The hook only works while the PM has a turn. A PM that finished its turn sees nothing until the
human writes to it, so a message that unblocks it would wait for the human anyway.

- **opencode:** the same plugin, `inbox.js`, watches `inbox/` and starts
  `adapters/opencode/wake.py` for every mailbox that changes. It runs in the plugin because the
  opencode service outlives every turn, while a waker started from a PM's shell command left no
  trace in a real run. `wake.py` finds the PM's session (the newest top-level session that ran `inbox.py read inbox/ <PM>`, so a PM is
  findable after its first read), waits up to 30 minutes for it to be idle, and sends it one turn
  that says to read the mailbox. The turn shows live in the PM's window. It does not pass
  `--auto`: permission prompts still go to the human.
- **Claude Code (sesión interactiva):** el plugin `buzon-relay` de
  `adapters/claude/buzon-relay/` declara `watchPaths` en `classic.SessionStart` y despierta por
  `classic.FileChanged`, sin reloj y sin lanzar procesos mientras el buzón no cambia. Antes de
  correr `relay inbox read` hace `$.fs.stat` del archivo y compara el `mtimeMs`: un evento
  repetido sobre el mismo archivo no lanza ningún proceso. El argv de relay llega en
  `AGENT_RELAY_RELAY`, que el adapter escribe en el `.claude/settings.json` del proyecto; el plugin
  no arma rutas relativas. En `claude -p --resume` el plugin no abre turno (el driver ya lo hace):
  solo actúa cuando `isInteractive`.
  - Instalación (decisión P1(a)): el escritor nativo es
    `crates/relay-cli/src/cmd/skill_al_dia/plugin_claude.rs`, invocado por el gate de
    `skill_al_dia`: al arrancar (cada comando `relay`) chequea el proyecto dueño del buzón y,
    si `env.AGENT_RELAY_RELAY` nombra un archivo que ya no existe, lo reescribe a
    `["<skill>/bin/relay"]` y lo dice por stderr; el comando `relay skill_al_dia <buzón>` además
    fusiona en `<proyecto>/.claude/settings.json` el marketplace `directory` (`agent-relay`,
    apuntando a la skill instalada), `enabledPlugins` (`buzon-relay@agent-relay`) y
    `env.AGENT_RELAY_RELAY` cuando falta la clave, sin tocar `~/.claude/settings.json` ni ninguna
    otra clave del proyecto. La versión del plugin (0.3.0) sube cada vez que cambia `hooks/`:
    `plugin.json` y `.claude-plugin/marketplace.json` se mueven juntos o el caché del marketplace
    no se refresca.
  - Respaldo (opción (b), solo si la aceptación única del marketplace bloquea):
    `claude --plugin-dir <skill>/adapters/claude/buzon-relay`. No escribe nada.
- **No timer: a session gets its mail when it stops.** Idle, it wakes at once, whatever the tag.
  Busy, it gets nothing; when the turn ends, one turn carries every unread message, including what
  arrived during the work (owner, 2026-11-05, replacing a 120 s debounce for the PO).
- **No cap on wakes** (owner, 2026-11-04). No id wakes a PM twice: a PM that read a message and is waiting on someone else is left alone, and an
  ack, which also changes the mailbox, wakes nobody.
- A PM that never ran `inbox.py read` (it opened the file with `cat`) is not findable: its line in
  the log says `skipped: no opencode session`. Its next turn shows the pending line; once it reads
  with `inbox.py read`, it is.
- Every decision (woke, capped, skipped and why) is a line in `inbox/.wakes.log`, which is also
  what the cap counts. Read it at the daily next to `check`.

## A pause has an owner, and the sweep keeps watching it

To stop everyone (a history rewrite, a move of the repo), write `<owner PM> <ticket> [why]` on the
first line of `inbox/.pausa`. While it exists:

- `lanzar` launches only the owner's devs; the rest stay queued and go when the pause is lifted.
- The sweep nudges only the owner, after 5 min idle instead of 20. If the owner is still idle 15 min
  in, already nudged, the PO gets a `[bloqueo]`, once per idle stretch.
- A PM whose wake fails is still reported to the PO, paused or not.
- The sweep reaps no worktrees: a reap creates `conserva/` branches in the middle of a rewrite.
- An empty `.pausa` is a pause without owner: the PO is told once, and everyone stays held.

Never pause by stopping the sweep (`launchctl bootout`): `guard.js` blocks it. Why
(2026-11-05): the ORDEN-5 plan did exactly that; its owner went idle with the pause on, four PMs
failed to wake and were never reported, and the owner had to notice it by hand an hour later.

The same reap deletes what already served its purpose (`opencode session delete`): the one-shot dev
that `reap_finished` already processed (in `.aviso-dev`, idle, with a parent or launched by
`lanzar.py`) and the PM session replaced by a newer one of the same mailbox (idle, with no
unprocessed children, and current in no other mailbox). Each deletion is a line in `.wakes.log`;
The motor does it natively; there is no dry-run entry point.

## The PM never waits on its dev

A PM launches a dev and goes on with other work. It does not poll. Every minute the motor checks: for each dev session in `inbox/.lanzar/log` that finished in the last 30 minutes
and did not run `inbox.py send --to <its PM>`, the PM gets one `[encargo]` from `lanzador`:
«<ticket> terminó y entregó sin avisarte» (a commit, a `reported` row, or the expected report) or
«terminó sin entregar», with the commits and the session id. That wakes it. A dev that did write
to its PM gets no second message. Commits are read from the output of `git commit` only, and
«wrote to its PM» means a shell call that ran `inbox.py send --to <PM>`, not a file that mentions
it.

Para nuevos devs aislados, el aviso exige un recibo `.delivery` válido con commit del encargo:
ni una fila reported ni enviar un mensaje sustituyen esa entrega. El PM recibe el directorio,
pedido y SHA para verificar y preparar el PR. El PO presenta localhost, hace merge y retira
preview/worktree con `dev_worktree.py cerrar` (ver `pr-preview.md`). El barrido
genérico conserva esos worktrees hasta el cierre verificado.

## PRs que despiertan al PO

El PM sigue enviando el enlace del PR por buzón. Como respaldo, el barrido existente de 5 minutos
consulta GitHub para los PRs abiertos no draft contra main y entrega al PO un aviso por
repositorio/PR/HEAD. Una actualización de HEAD genera otro aviso y exige revisar el SHA nuevo.
El barrido usa el mismo wake y deduplicación de sesión: despierta al PO idle, conserva el aviso
si está busy y lo vuelve a atender cuando termina, sin interrumpirlo. Si no hay sesión de PO,
el mensaje permanece en su buzón. Abrir un PR o recibir este aviso no acredita gate verde ni
autoriza merge. Errores de consulta se registran como fallo de observación, no como cero PRs.

El registro de avisos vive en inbox y persiste aunque se archiven mensajes; no se consulta solo
la primera página de PRs. No requiere webhook ni otro servicio.

Con PR en revisión se congela la línea, no el trabajo: el barrido de oportunidades sigue
listando como lanzables los tickets siguientes sin choque con los archivos del PR, y el PM los
integra después del merge (`relay inbox`: `_oportunidades`, `_archivos_pr_por_pm`).
