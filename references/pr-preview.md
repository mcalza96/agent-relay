# Revisión de PR en localhost y cierre a cargo del PO

El PM registra el PR con `registrar-pr` después de revisarlo; ese comando avisa al PO
(ver `file-mode.md`). El PR sale de la rama del pedido; si hubo que traerla al main actual, el PM
usó `reubicar` y repite `registrar-pr` con el head nuevo. Entrega al PO el PR, el SHA revisado, reporte y evidencia técnica. El PO es responsable
de la vista previa para el dueño y de su cierre después del merge, incluido worktree y rama.
El PM conserva la revisión técnica y la escritura de closed en el tablero. El aviso del PR
se envía al buzón del PO; el barrido de 5 minutos cubre omisiones y HEAD nuevos (ver `inbox.md`).

## Antes de pedir revisión al dueño

0. Con línea, el localhost es el del worktree de la línea del PM: se revisa ahí, no se levanta otro.
   Un worktree admite un solo servidor (el guard bloquea el segundo, regla `servidor-duplicado`).
1. El PO ejecuta `dev_worktree.py preview <gestion/inbox> --pr <N>` (o `--pedido <ID>`). En un solo
   paso hace lo que sigue en 2 a 5: reutiliza el preview registrado si sigue vivo; si no, usa el
   worktree del pedido en el head del PR (o crea uno detached `<worktree>--preview`), enlaza los
   archivos de `preview_env = [".env"]` de `.scrum.toml` (sin la clave no enlaza nada), arranca
   `next dev` en un puerto libre de loopback (3100–3199) respetando el tope de 5 servidores next,
   espera hasta 120 s (`--espera`) a que la portada responda sin 5xx ni redirección a login y lo
   registra. Si no queda listo, baja lo que arrancó, no registra nada y muestra el final del log.
   Responde `url`, `estado_portada` y `log`. Sigue con el paso 5 (rutas afectadas) y el 6.
   A mano, como respaldo: `registrar-preview --preparar` para el pedido que el dueño quiere revisar.
   El helper consulta el recibo y el HEAD del PR abierto. Si responde `reutilizar`, usa la URL
   registrada. Si responde `arrancar`, usa el directorio, SHA, puerto libre y host indicados.
   Un bloqueo del helper se informa al dueño. El PM envía el PR y SHA revisados al PO.
2. Usa un worktree del SHA exacto del PR. Comprueba HEAD y que no hay cambios de aplicación
   pendientes que alteren lo mostrado. El servidor no corre sobre el checkout compartido.
   Usa el comando de desarrollo/preview del proyecto y un puerto libre, limitado a loopback.
3. Verifica la configuración antes de arrancar: localhost no implica DB local. Identifica
   stack y base local/remota sin mostrar credenciales; usa la configuración aprobada del
   proyecto, sin copiar .env a ciegas. Revisar una UI no autoriza migraciones ni escrituras
   de prueba sobre datos reales. Si falta configuración, comunica el bloqueo.
4. Registra URL, rutas, PR, SHA, worktree, comando, PID/job del runtime, identidad al inicio
   (fecha de arranque y cwd), puerto, log y responsable. Usa el mecanismo persistente de
   procesos del runtime; conserva la identidad que permitirá detenerlo al terminar.
5. Comprueba respuesta HTTP y contenido de las rutas afectadas, no solo la portada ni un
   mensaje Ready. Detecta redirecciones a login y errores de datos; no entregues una página
   de error como preview válido. Si el PR cambia, actualiza y verifica el nuevo SHA y solicita
   de nuevo la revisión visual.
6. Abre la URL localhost en el navegador del dueño con la herramienta disponible y envía
   en el mismo mensaje: enlace al PR, URL/rutas directas, qué cambió (antes → después),
   qué debe observar/probar y cualquier limitación real. Para cambios responsive, incluye
   los tamaños afectados. El dueño no debería tener que preguntar «¿qué mejora debo ver?».

El PO espera el visto bueno del dueño en cambios visibles antes de hacer merge. Si un PR
no produce una aplicación revisable en navegador, explica esa limitación y presenta la evidencia
pertinente; no levanta un servidor vacío para simular una revisión.

## Después del merge

Vía normal, con las firmas que exija `merge_autoriza` (mergear las verifica sobre el SHA exacto): `dev_worktree.py mergear <gestion/inbox> --pr <N>` (o
`--pedido <ID>`). Mergea con `--match-head-commit` el head que el PM registró (si cambió, rechaza sin
mergear), toma el merge commit, ejecuta `cerrar --sincronizar` (gate, preview, worktree, rama,
despliegue) y le manda al PM el encargo de marcar closed con la evidencia. Si el cierre falla, el merge
queda hecho y el error trae el comando `cerrar` para repetirlo; si el PR ya estaba mergeado, retoma el
cierre sin volver a mergear. `pr-watch` no recuerda cierres de merges con menos de 30 minutos. Los pasos
de abajo describen lo que hace, y sirven de respaldo a mano.

1. El PO revisa alcance, prioridad, dependencias y checks vigentes, obtiene el OK visual del
   dueño y hace merge con la estrategia configurada del repositorio. Confirma PR merged y SHA integrado. En esa misma gestión, detiene el preview oficial
   y los duplicados propios registrados. Si creó el proceso otro agente, coordina su detención
   con ese responsable y comprueba el resultado; no evade el guard de procesos.
2. Detiene solo el job/proceso identificado al inicio, revalidando identidad/cwd. No mata por
   nombre ni toma el primer PID de un puerto: podría ser un cliente o un servidor ajeno.
   Comprueba que el proceso terminó y que no queda listener de ese preview en su puerto.
   Una petición HTTP fallida por sí sola no acredita que el proceso terminó.
3. Con el preview detenido, sincroniza main de forma segura y ejecuta desde el principal:

   ```sh
   relay dev_worktree cerrar <buzón> --pedido <id> --integrado <SHA-actual-main>
   ```

   El gate del SHA integrado debe pasar. El helper conserva la entrega si no puede verificar
   sesión idle, árbol limpio o integración. No se borra worktree/rama al hacer commit, abrir PR
   ni dar OK visual. Para worktrees anteriores sin metadata administrada, exige las mismas
   verificaciones y usa `git worktree remove` sin force y borrado local seguro de rama.

   `cerrar` deja en el recibo `despliegue.estado` del SHA integrado, leído de los statuses de
   GitHub. Integrado no es publicado: con `bloqueado_cupo` (p. ej. «Deployment rate limited»)
   o `fallido`, el PO avisa al dueño que el merge está en main pero no en el sitio, y no anuncia
   el cambio como entregado. Con `pendiente`, lo confirma antes de anunciarlo:
   `relay despliegue estado <repo> <SHA>` (sale 1 si está bloqueado o falló).
   Incidente que lo originó: el 2026-11-10 tres merges quedaron sin desplegar por el cupo diario
   y se cerraron sin que nadie lo notara.
4. Si hubo un worktree extra exclusivo para preview, lo retira también, después de comprobar
   árbol limpio e integración. No elimina directorios compartidos, ramas remotas ni datos/DB.
5. Registra localhost apagado, gate y ausencia de worktree/rama local, y envía la evidencia al PM.
   El PM entonces marca closed. Si falla algún paso, comunica el pendiente y conserva reported;
   el dueño no tiene que recordar pedir la limpieza. Un PR abandonado o rechazado también exige
   detener su preview, conservando los commits mientras no exista una decisión sobre la entrega.

## Cierre único verificable

El PO comprueba el preview antes de arrancar y registra el listener antes del merge. La vía
normal hace las tres cosas en un comando:

```sh
relay dev_worktree preview <gestion/inbox> --pr <N>
# Respaldo a mano:
relay dev_worktree registrar-preview <gestion/inbox> --pedido <ID> --preparar --puerto <puerto>
# Si hace falta un worktree detached, agrega --directorio <ruta> a la comprobación.
relay dev_worktree registrar-preview <gestion/inbox> --pedido <ID> --pid <PID-listener> --puerto <puerto> --directorio <worktree-preview> --sha <SHA-revisado>
# Solo para cambios sin revisión en navegador:
relay dev_worktree registrar-preview <gestion/inbox> --pedido <ID> --sin-preview
```

El PO reutiliza número, repositorio y rama real del PR registrados por el PM; no infiere la
rama desde el lanzamiento. `--pr` es opcional y, si se usa, debe coincidir con el recibo.
`--rama-pr` solo comprueba la rama observada en GitHub; nunca la impone. Un recibo histórico
del mismo PR puede corregir su rama equivocada con esa consulta verificada.
El SHA del preview debe coincidir con el head real del PR. Si cambió, el PM revisa el nuevo
head y repite `registrar-pr`. El recibo conserva el commit original y el preview previo con
su identidad y SHA; `preview_current=false` impide confundirlo con el head nuevo. No acepta
sustituir ese proceso ni usar `--sin-preview` para borrar su registro. Si el preview quedó
obsoleto, comunica el bloqueo y conserva la entrega; ese registro no autoriza iniciar,
reiniciar ni detener otro proceso. El PO conserva la evidencia del PR/SHA.
Después del merge ejecuta el comando completo indicado en el aviso, con **inbox**, no gestión:

```sh
relay dev_worktree cerrar <gestion/inbox> --pedido <ID> --integrado <SHA-origin/main-actual> --sincronizar
```

El helper sincroniza main solo por avance directo y sin cambiar el checkout compartido;
si main está en uso y atrasado, se detiene para sincronización segura en ese checkout.
Exige el gate integrado verde antes de señalar únicamente el PID registrado con SIGTERM,
verifica que terminó y que el puerto quedó libre, y recién entonces retira la entrega.
Si el proceso todavía está terminando, se repite el mismo comando; no escala a SIGKILL.
Un error conserva el recibo pendiente y el worktree. No ocultar el exit code con `| tail`.
No usar unlock, remove, branch -D ni update-ref manuales para evitar un rechazo del helper.
Un preview adicional debe usar un worktree detached dedicado, limpio y del mismo repositorio.
El helper comprueba nuevamente su SHA y limpieza antes de retirarlo sin force, junto con el
worktree del encargo. El PM marca closed solo con recibo `status=closed`. Un recibo cuyo worktree ya desapareció
antes del gate exige revisión explícita: el barrido avisa, nunca fabrica un cierre.

La máquina admite como máximo 5 servidores `next` a la vez (guard, regla `tope-servidores`).
El guard bloquea `kill` sobre `next dev`, así que dev, PM o PO liberan un cupo, también de otra
sesión, con el helper. El motivo y quién lo bajó quedan en `<inbox>/.servidores.log`:

```sh
relay dev_worktree detener-preview <gestion/inbox> --pid <PID-listener> --puerto <puerto> --por <tu buzón> --motivo "<por qué>"
```

Solo apaga un servidor `next` que sea el único listener del puerto. Rechaza el del checkout
principal (el localhost del dueño) y el preview registrado en una entrega abierta, que se
apaga con `cerrar`. Envía SIGTERM con la misma verificación
de identidad; si sigue terminando, se repite.

`merge_autoriza` es una lista no vacía, por ejemplo `["po", "tecnica"]`; si falta, se exige
`po`. `dev_worktree.py aprobar --pr <N> --sha <HEAD>` registra la firma que corresponde a
`AGENT_RELAY_BUZON` (`PO` o `claude`) en `.sesiones/aprobaciones.jsonl`. El programa valida
el SHA exacto. El buzón ofrece una garantía de procedimiento del harness, no una prueba
criptográfica de identidad frente a quien pueda sobrescribir la variable de entorno.

`ui` en la configuración versionada (`.agent-relay/proyecto.toml` manda, `.scrum.toml` rellena, leída de origin/main) decide preview: `false` no pide preview salvo `preview: si` en el ticket; `true` o sin declarar fallan cerrado; una lista de globs (p. ej. `["app/**", "*.tsx"]`) pide preview solo si el diff `base...pr_head` toca algún archivo que calce.
