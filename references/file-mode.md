# File mode: tickets as files, `STATUS.md` as the board

Use file mode when the human launches each dev session by hand, or when no kanban tool exists.
In this mode the board is a markdown table that every agent can read and edit.

## Layout

```
<epic>/
  EPIC.md            # goal, lanes, rules that never break, suite commands, DoD
  STATUS.md          # the board (template in templates/STATUS.md)
  PROMPT-AGENT.md    # shared rules every dev prompt points to
  CLOSING-PLAN.md    # only once the epic needs one (references/closing.md)
  <TICKET-ID>.md     # one file per ticket (templates/TICKET.md)
  reports/
    <TICKET-ID>.md            # the dev's report
    <TICKET-ID>-review.md     # the PM's review, with each return appended
```

Objectives and the PO's directives live outside the epic folder, in `focus/` (project and
lines of work; `references/focus-log.md`).

## `STATUS.md` rules

- One row per ticket, with these columns: ticket, lane, depends on, state, agent, report, updated.
- To create a ticket, write `epic-*/tickets/<ID>.md` and add its row with
  `relay status alta <raíz> <ID> --titulo "..." --pm PM-x [--depende "..."]`: it writes
  `pending` with today's date, rejects an ID that already has a row in any STATUS (or has no
  ticket file), and commits through `gestion.commitear` like `marcar`.
- Each agent edits **only its own row**.
- States are `pending → in progress → reported → (returned → in progress →) closed`.
  `pending`/`in progress`/`reported`/`closed` se derivan de los recibos y de `origin/main`; a mano
  `relay status marcar <raíz> TICKET` solo para `deferred`, `dropped` y `returned`.
- `dropped` abandons a ticket without delivery: it is final like `closed`, is reached from `pending`,
  `in progress`, `deferred` or `reported`, and requires `--nota` with the reason. Rows that say
  `superseded` or `descartado` are corrected by hand to `dropped`.
- `closed` se deriva de TRES fuentes que se suman: recibo integrado en `origin/main`, trailer `Cierra: <TICKET>` en main, o PR mergeada a main con `<TICKET>:` / `<TICKET> ` en el título (con su merge commit en `origin/main`); con `## Partes` declarando n ≥ 2 el título cierra solo con `(parte n/n)` del mismo n, y sin forja rigen las dos primeras.
- Only the PM writes `closed`, `closed (with notes)`, `returned`, `deferred`, or `dropped`. Excepción
  (dueño 2026-11-11): el barrido escribe `closed (auto: <sha8> en origin/main <fecha>)` en la fila
  `reported` cuyo commit entregado ya es ancestro de `origin/main`; el retiro de worktree/rama
  sigue siendo `relay dev_worktree cerrar`, esto solo mueve la fila.
- The `updated` time comes from `date`, never from memory.
- One row change to `in progress` corresponds to one dev session. A session never moves two rows.
- Deferred tickets stay visible in the table, marked `deferred (<why>)`, so nobody picks them up.
- The `Ticket` column holds **only `ID` + short title** (one phrase, no bitácora, no hashes, no counts, no gates). The bitácora lives in `reports/<ID>.md`. This is new in SKILL-E: old rows with long bitácora stay as-is, new rows follow this rule.

## Lanes

Antes de delegar una lane, el PO aplica «PO: establecer los PM antes de delegar» de `SKILL.md`:
reutiliza una sesión principal persistente por PM y registra su identidad, buzón y focus.
Los encargos sucesivos van a ese buzón; los devs de cada encargo siguen siendo one-shot.

A lane is a set of files that only one agent may touch at a time. Two agents writing the same file
overwrite each other, and the board never notices.

- Declare the lanes in `EPIC.md` with their exact paths, for example:
  - `CORE`: the pipeline scripts;
  - `SOURCES`: the source registry;
  - `TESTS-SPEED`: the test runner.
- Each ticket names its lane and lists the files it may touch, with approximate line ranges.
- Tickets in the same lane run one after another. Tickets in different lanes can run in parallel.
- When a ticket must touch a file from another lane, it says so explicitly, and the PM sequences it.

## Cierre de rama

- Para worktrees administrados: el PO usa `relay dev_worktree cerrar` después de su merge, de apagar la vista previa y del gate integrado. El helper retira worktree y rama local; no se borran a mano al hacer commit ni al abrir el PR.
- El gate sale de `gate = "<comando>"` en `.agent-relay/proyecto.toml` (p. ej. `gate = "npx tsc --noEmit && npx vitest run"` en un proyecto Node): corre con `sh -c` en un worktree temporal limpio del SHA, bajo un candado global de máquina. Sin `gate` se usa `scripts/verificar-commit.sh <sha>` en el checkout principal.
- Una entrega que no se va a integrar, o que un relanzamiento marcó `superseded`, no se cierra: se retira con `relay dev_worktree descartar <buzón> --pedido <ID> --causa <rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa>` (apaga el preview, borra worktree y rama, marca el recibo `descartado`).
- Para ramas no administradas, solo tras integración y DoD verde: `git branch -d <rama>`, local y sin borrar la rama remota.
- `conserva/*` creado después de `v1` queda como deuda con expiración (fecha en la fila o en el nombre).

## Ticket parts and STOP points

When a ticket needs a human decision in the middle, split it into parts (A, B, C).

- Each part ends with **STOP**: the dev reports, the PM verifies, and the human decides.
- Example: A proposes three candidates and stops. The human picks one. B prepares the input and
  freezes it. C runs the pipeline.
- Without STOP points, the dev makes the decision that belonged to the human.

### Structural figures come from a query on the exact symbol

A ticket or report that states a structural figure («N callers», «M places decide X», «reaches K
symbols») cites the query that produced it, run on the exact symbol: `mcview --orient
file:symbol` or `mcview --sequence ENTRY --all`, with the command pasted as in rule 1. A grep of
the files that import a module is not a figure: it counts modules that use any helper of it, not
the callers of the function the ticket is about. Why (2026-12-17): the PO reported «14 enqueue
decisions» from importers of `merge_auto`; the real number was one decision
(`merge_si_cumple`) called from three places, and a dev was launched on the wrong scope.

## The review file

The PM writes `reports/<ID>-review.md`:

- a header with the verdict and the real time;
- a section «what is real», verified one item at a time;
- for a return: numbered findings (E1, E2, ...), each with the evidence and what must change.

Each return round is appended as «Return N · PM review (time) · verdict», so the history stays
in one place.

## Lanzamiento desacoplado (CAL-25)

El ID del pedido queda en el título de la sesión y en el log. Un arranque reserva cupo antes de
ejecutar; el ID se registra apenas llega y los arranques inciertos conservan su `.json.claim`.
El siguiente intento del lanzador reconcilia esos claims por identidad exacta, sin relanzarlos.
Si no se puede identificar una sesión, el PM recibe el bloqueo: no debe borrar el claim ni
reenviarlo sin comprobar en el runtime qué ocurrió. Los claims anteriores a este mecanismo
no se adjudican a una sesión por parecido de título.

Una entrega existente o una sesión terminada con éxito bloquea otro encargo del mismo ticket.
Después de revisar y devolver el trabajo, el PM usa `relay inbox lanzar ... --retry` con el prompt
de devolución. El indicador queda registrado; no permite saltar un pedido activo o incierto.
Al relanzar, el recibo `delivered` del intento anterior pasa a `superseded` con
`superseded_by` apuntando al pedido nuevo: deja de contar como entrega abierta. Su worktree
queda en disco hasta que se retire; si su PR ya se mergeó, se cierra con `cerrar` como cualquier otra entrega.

El PM encola devs con `relay inbox lanzar inbox/ --pm PM-x --ticket CAL-n --prompt <ruta> --repo <aplicación>` en
`inbox/.lanzar/`; el plugin del servicio los lanza con `opencode run --title "dev <ticket>"`.
`inbox/.lanzar/log` guarda la trazabilidad (pm, ticket, session, prompt); el título `dev <ticket>`
permite a `relay medir` distinguir devs de PMs. Tope: 10 devs en la máquina, sin tope por PM
(`[topes] devs_maquina`), en cola FIFO. Un ticket no se encola dos veces mientras haya uno en cola, tomado o con dev vivo: `lanzar` dice `en cola, no reintentes, mira inbox/.lanzar/log` (D-285). No toques `inbox/.lanzar/` a mano.

## Worktree temporal y cierre verificado

El proyecto se guarda al encolar (`--repo`, o el Git del directorio actual). Nunca se infiere de
la carpeta del buzón. Antes de arrancar, el lanzador exige las entradas canónicas commiteadas en
`main` y crea `.scrum-worktrees/<proyecto>/<pedido>` junto al checkout principal, con rama
`dev/<pedido>`. Usa el `main` actual al lanzar, sin copiar cambios pendientes ni `.env`.
Reescribe las rutas absolutas de la app en el prompt; conserva las rutas del buzón y de gestión.
La metadata privada de Git mantiene el mismo buzón aunque `.agent-relay/local.toml` use una ruta relativa.

El dev hace commit de lo suyo, escribe su reporte en gestión citando ese SHA y ejecuta, desde su worktree:

```sh
relay dev_worktree entregar <buzón> --pedido <id> --commit <SHA>
```

Esto registra `.lanzar/<id>.delivery`; un reporte sin commit no acredita una entrega de código.
`entregar` rechaza una rama con copias de archivos de gestión y, si el ticket existe en
`<gestión>/*/tickets/<ID>.md`, un reporte `reports/<ID>.md` que falte o no cite el SHA. Si main (o la
línea) cambió los mismos archivos desde la base, avisa por stderr para que el PM reubique.
### Dev: commit y entrega

El dev entrega el SHA y reporte en su worktree; no hace push, abre PR ni integra a main.
El recibo `.delivery` no cambia el estado a closed *escrito*: `status.estado_derivado` lo lee y
el tablero sale `closed` cuando la entrega está en `origin/main`, sin `relay status marcar`.
Solo `deferred`, `dropped` (con nota) y `returned` se escriben a mano en la celda; los tickets
con partes las declaran en `## Partes`; una enmienda que parte el trabajo declara `## Partes` antes de registrar la PR, porque con n ≥ 2 el título cierra solo con `(parte n/n)`.
`deferred` sale con `relay status reactivar … --nota "<porqué>"`; `dropped` no sale.
REGISTRO-EXIGE-PARTES: si el título declara una parte (empieza con el ID seguido de `(…)`, o trae `(parte k/n)`) y el ticket no tiene `## Partes` con n ≥ 2, `registrar-pr` rechaza antes del gate: `registrar-pr no registra el PR #N: el título declara una parte («<calificativo>») y el ticket <T> no tiene ## Partes; agrega ## Partes al ticket con una viñeta por parte (references/file-mode.md) o quita el calificativo del título; no se corre el gate`.
La parte siguiente se vuelve lanzable cuando la anterior está en main y sus dependencias están cerradas.

### PM: verificación, push de rama y PR (pedidos sin línea)

Los pedidos con línea no pasan por aquí: se integran a la línea con `integrar`, la línea se
registra con `registrar-pr --linea` (atrasada con fusión limpia se registra tal cual) (ver «Línea»).
`registrar-pr --pedido` rechaza un pedido con línea y muestra el comando `--linea` exacto.

El PM comprueba el recibo, el diff y los candados del SHA entregado; no corre la suite a mano
para verificar el PR: `registrar-pr` corre la selección de la entrega sobre el head exacto y en rojo
no registra; `mergear` corre la completa una vez sobre el head revisado (reuso por árbol) y en rojo
no mergea. Si hay errores que requieren cambiar código, devuelve el trabajo a una nueva sesión de dev;
no implementa lo que después revisará.

Si la fusión de la entrega (sin línea) con origin/main tiene conflicto de texto, el PM la reubica **en el worktree
del pedido**, nunca en una rama o worktree paralelo (`/tmp/wt-*-pr`, cherry-pick a mano): la cabeza
transplantada se rechaza y la entrega queda viva hasta reubicar en su worktree.

```sh
relay dev_worktree reubicar <gestion/inbox> --pedido <ID>
# si informa conflicto: resuélvelo en el worktree del pedido, git add <archivos>, y
relay dev_worktree reubicar <gestion/inbox> --pedido <ID> --continuar
# o vuelve a la entrega original:
relay dev_worktree reubicar <gestion/inbox> --pedido <ID> --abortar
```

Exige la sesión del dev idle y el worktree limpio en el commit entregado. Fusiona origin/main en
la rama del pedido (commit "Sincroniza …", como `linea sincronizar`), y el recibo pasa a apuntar
al commit reubicado y guarda `reubicada: [{desde, sobre}]` como historia. Resolver un conflicto de
integración es la única edición que el PM hace en una entrega. `reubicar` solo admite pedidos sin
línea: un pedido de línea se rechaza y deriva a `integrar` + `linea sincronizar`.
Un cherry-pick con conflicto resuelto en otra rama cambia el patch: `registrar-pr` y `cerrar` no pueden reconocerlo y la entrega queda viva para siempre
(22 de 49 entregas del 6 al 9 de noviembre de 2026).

Antes del push, si el proyecto despliega en un hosting con cupo diario, el PM consulta
`relay despliegue cupo <repo>` (tope en `AGENT_RELAY_TOPE_DESPLIEGUES`).
Con `cerca: true` (80 % o más) junta las entregas en la línea en vez de un push y un PR por
pedido; `registrar-pr` repite la medición en el recibo y la avisa por stderr. El proyecto debe
además no construir previews alojados de las ramas de agente: la revisión es en localhost y
cada push intermedio gasta cupo (ver README, «Requisitos del proyecto»).

Una vez verificado, hace push únicamente de la rama del encargo al remoto acordado, sin push a
main, y abre el PR contra main. Si ya había subido la rama antes de reubicar, la actualiza con un
push normal (fast-forward) solo sobre esa rama.
El PR explica problema, comportamiento resultante, alcance, dependencias y evidencia de pruebas;
registra ticket, pedido, SHA revisado y reporte. Antes de avisar al PO, el PM registra el PR:

```sh
relay dev_worktree registrar-pr <gestion/inbox> --pedido <ID> --pr <N> --sha <HEAD-revisado>
```

(Con línea no se usa `--pedido`: el PR se registra con `registrar-pr --linea`, ver «Línea».)

El helper verifica origin, repositorio GitHub, PR contra main, rama y head reales; conserva el
commit entregado separado del head revisado. `registrar-pr` le manda al PO el aviso «PR listo» con PR,
pedido, head, reporte, sus secciones «Decisiones fuera del ticket» (si no dice «Ninguna») y «Qué mirar con sesión» y el comando de preview; el PM no lo escribe a
mano. Usa el token de `pr-watch`, que así no lo duplica, y no se repite para el mismo head.
Un commit nuevo invalida la verificación anterior: el PM revisa el nuevo SHA y repite `registrar-pr` antes de entregarlo al PO.

### PO: vista previa, merge y cierre operativo

El PO es también el técnico: un solo rol (lo ocupa la sesión de claude) con un solo buzón,
que resuelve `relay roles`. Una sola firma del rol mergea: sin UI basta la firma técnica
más el gate sobre el head exacto; con UI el rol firma tras presentar el preview al dueño.
Nunca hay dos firmas del mismo actor, y no hay retoque propio: un PR sin pedido no mergea (la única excepción es el PR que el PO abre él mismo: `registrar-pr --pedido-propio`, ver SKILL.md).
El PO presenta al dueño una vista previa localhost del SHA actual del PR, explica qué cambió
y qué revisar, y obtiene su visto bueno en los cambios visibles antes del merge.
Después del merge apaga y verifica el servidor, sincroniza main sin tocar cambios ajenos y
retira el worktree/rama con `relay dev_worktree cerrar --integrado <SHA-actual-main>`.
El helper exige sesión idle, árbol limpio, entrega integrada y gate del SHA exacto desde el
principal. Si falla, conserva el trabajo; el PM mantiene reported hasta tener evidencia de cierre.
El protocolo completo y el registro de preview/cierre están en [pr-preview.md](pr-preview.md).

Pedidos anteriores sin proyecto quedan bloqueados y avisados, sin paralizar pedidos válidos.
El plugin pasa `--repo` explícito al lanzador para los pedidos anteriores; un fallo de preparación
previo al CLI deja `.json.blocked`, libera cupo y avisa: se corrige y se encola un pedido nuevo.
Los inicios inciertos después de intentar el CLI conservan su reserva y no se relanzan.

## Línea: una rama y un localhost por PM (solo si el ticket la declara)

La línea es la excepción, no el default (dueño, 2026-11-27, MOTOR-PR-POR-PEDIDO). Declara
`**Línea:** <nombre>` en la cabecera del ticket solo cuando varios cambios deben verse juntos en
un solo localhost. Ese pedido parte de `pm/<nombre>`: el PM integra a sus devs (`integrar`), abre
UN solo PR por línea (`linea sincronizar` solo si la fusión con main tiene conflicto); una línea
puede cerrarse con 1 pedido. `registrar-pr --pedido` rechaza un pedido que tiene línea y muestra
el comando `registrar-pr --linea` exacto; `reubicar` también lo rechaza y deriva a `integrar` +
`linea sincronizar`.

Sin declaración, cada pedido sigue su propio camino: entregar → push de la rama →
`registrar-pr --pedido` → preview → `mergear --pedido` → `cerrar --pedido`. No se integra, no se
congela y no se cierra línea; `reubicar` solo entra si main avanzó con conflicto (con fusión limpia
`mergear` integra la PR atrasada).

Cada PM con línea declarada trabaja en `pm/<línea>`: `lanzar` usa la línea que el ticket declara o
la que el PM pasa con `--linea`; sin declaración no se abre ni se reutiliza ninguna línea. Si el PM
tiene varias abiertas, `--linea` elige.
El PM muestra lo integrado en un solo localhost, el `next dev` del worktree de la línea, que recarga
solo con cada `integrar`; no levanta uno por entrega. Por qué (dueño, 2026-11-12): un PM tenía 8
localhost encendidos y 73 de 92 entregas de 3 días salieron sueltas, cada una con su preview.
Antes (2026-11-10): Por qué (2026-11-10): repost fueron 5 PR de PM-nucleo en un día; `MuroFeed.tsx` y
`TarjetaTransaccion.tsx` aparecen en 4 de ellos, y cada PR costó una revisión del dueño y un deploy.

```bash
relay dev_worktree linea abrir inbox/ --linea repost --pm PM-x --repo <aplicación>   # rama pm/repost desde main
relay inbox lanzar inbox/ --pm PM-x --ticket SIM-n --prompt <ruta> --repo <aplicación> --linea repost
relay dev_worktree integrar inbox/ --pedido <id>          # tras verificar la entrega: merge --no-ff a pm/repost
relay dev_worktree linea sincronizar inbox/ --linea repost # trae origin/main con merge, nunca rebase
relay dev_worktree registrar-pr inbox/ --linea repost --pr <n> --sha <head de pm/repost>
relay dev_worktree registrar-preview inbox/ --linea repost --sin-preview
relay dev_worktree cerrar inbox/ --linea repost --integrado <SHA-main> --sincronizar
```

- El dev parte del head de `pm/<línea>`, no de main, y trabaja igual que siempre en su worktree.
- `integrar` hace el merge en el worktree de la línea (`.scrum-worktrees/<app>/linea-<nombre>`),
  nunca en el checkout principal. Si hay conflicto, el PM lo resuelve ahí, hace `git add` y
  `git commit`, y repite `integrar`.
- **Tope: 5 pedidos; mínimo 1.** El PR de la línea se abre al cerrarla o al llegar a 5, lo que ocurra primero;
  `integrar` rechaza el sexto hasta que la línea se cierre (dueño, 2026-11-10).
- No sincronices por rutina: `registrar-pr` y `mergear` aceptan la línea atrasada con fusión limpia; `linea sincronizar` solo ante conflicto. El PR se mergea con **merge commit**: con squash o
  rebase los SHA de los devs dejan de estar en main y `cerrar --linea` se niega a cerrar.
- `cerrar --linea` cierra cada pedido integrado con el gate de siempre y retira el worktree y la
  rama de la línea (vale con 1 pedido integrado). Una entrega no integrada queda abierta y se informa en `sin_integrar`.
- Un worktree tiene un solo localhost: el guard bloquea un segundo `next dev`/`npm run dev` donde ya
  escucha uno (regla `servidor-duplicado`) y dice el puerto que ya está arriba.

## Sync

If agents write to a different copy of the tree (another machine, a desktop folder), sync it in
both directions after every edit, without deleting anything. For example, run
`rsync -au a/ b/ && rsync -au b/ a/`.
