# <ID> · supervisor review (<time from date>) · **<CLOSED | CLOSED (with notes) | RETURNED>**

## What is real (verified)

- The artifact was opened at `<path>`.
- Each pasted command was re-run, and it matches or it doesn't. Use `relay check_report <report> --run`.
- The session log was checked: the session `<id>` ran `<command>` at `<time>`, and it edited
  `<file>` at `<time>`.
- The gate row over the delivered tree: `<phases>` → `<result>`. The suite is not run again.
- Nothing outside the ticket's scope changed (hashes and mtimes).
- Runtime records: the session was one-shot (`prompts=1`), and its logbook agrees with them
  (test runs, duration; `adapters/opencode.md`, «Measuring a session»). The verdict and the cause
  of any return are recorded here and in the ticket's row.

## Returned (if any)

**E1 · <short name> (rule)**
- The evidence: what the report says, and what reality says.
- What must be pasted instead.

## Decisiones fuera del ticket

- Cada decisión del reporte: aceptada, revertida por el dev o elevada al dueño **antes** de `registrar-pr`.
  Una dependencia nueva o un cambio de alcance se resuelve con el dueño ahora, no tras el preview.
  `registrar-pr` copia la sección al aviso del supervisor.

## Qué mirar con sesión (para el aviso al supervisor)

- `registrar-pr` copia al aviso del supervisor la sección del reporte; corrígela en el reporte si falta algo.
  Nunca es motivo de devolución que falten capturas.

## Notes (closed with notes: form problems, no false data)

1. ...

## Closing actions

- SHA entregado y verificado por el supervisor: `<SHA>`; evidencia y resultado: `<ruta/comando>`.
- PR a main abierta por el motor: `<rama>` / `<enlace>`; HEAD revisado: `<SHA>`.
- Preview del supervisor: `<URL/rutas>`; SHA del PR: `<SHA>`; worktree: `<ruta>`.
- Servidor: `<comando, PID/job, identidad al inicio, puerto, log, responsable>`; stack de datos verificado sin secretos: `<local/remoto>`.
- Cambios explicados y pasos de revisión: `<antes/después y rutas>`; OK visual del dueño: `<referencia>`.
- Firma (`aprobar`) y merge: `<referencia>`; SHA integrado: `<SHA>`.
- Gate del SHA integrado desde principal: `<comando>` → `<resultado>`.
- Preview apagado: `<resultado>`; proceso propio detenido y puerto sin listener: `<evidencia>`.
- Cierre `relay dev_worktree cerrar`: `<resultado>`; worktree y rama local retirados: `<evidencia>`.
- Solo entonces: actualizaciones de `EPIC.md` o del tablero que este cierre requiere.

---

## Return 1 · supervisor review (<time>) · **<verdict>**

- What was checked again, and the result.
