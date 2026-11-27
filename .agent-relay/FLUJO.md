# FLUJO.md (generado)

> Generado por `relay generar` desde la fuente real (config, roles, PMs registrados, foco y decisiones vigentes). No editar a mano; el barrido lo regenera cuando cambia la fuente. Sin datos privados: ni IDs de sesión, ni rutas de máquina, ni contenido de buzones.

Ticket → worktree → gate → PR → aceptación del PO → técnica de claude → merge.

1. **Ticket:** una tarea por sesión; el dev trabaja en su propio worktree.
2. **Worktree:** el dev entrega un commit; no hace push, PR ni merge.
3. **Gate:** la suite completa corre una vez por árbol en `entregar`, `registrar-pr` y `mergear`; el dev corre solo los tests de sus Files.
4. **PR:** el PM verifica con evidencia y abre una PR por línea; la técnica firma sobre el head exacto.
5. **Aceptación:** el PO presenta los cambios al dueño; claude decide la técnica delegada y escala el resto.

## Qué impone el código

- `relay registrar --rol …` exige el hash vigente de esta carpeta; sin `.agent-relay/` o con hash viejo rechaza con los 3 pasos del README.
- Regeneración idempotente: misma fuente, mismo hash; el barrido la regenera cuando cambia la fuente.
- Sin datos privados en esta carpeta; la ruta de la gestión sigue en `.scrum.toml`.

