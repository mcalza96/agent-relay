# ORG.md (generado)

> Generado por `relay generar` desde la fuente real (config, roles, PMs registrados, foco y decisiones vigentes). No editar a mano; el barrido lo regenera cuando cambia la fuente. Sin datos privados: ni IDs de sesión, ni rutas de máquina, ni contenido de buzones.

## Dueño

El dueño del proyecto. Decide diseño, releases y prioridades; su palabra (vía portavoz o directa) rige sobre este archivo.

## Portavoz del dueño: claude (cuenta maestra)

Decide en nombre del dueño SOLO lo delegado: técnica de PRs (veredicto merge/no-merge) y candados con reemplazo verificado. Escala al dueño todo lo demás (diseño, releases, prioridades, conflictos entre líneas).

## PO (product owner): PO

Coordina las líneas y presenta localhost + cambios al dueño. Es el cuello secuencial: cada PR se anuncia al PO; solo si aprueba pasa a técnica. Lleva el backlog y fija el orden de lanzamiento.

## Roles declarados

- dev · harness opencode
- dueno · sin-rojo, candados-ok
- pm · harness codex · asignar
- po · harness codex · aprobar:po, asignar
- tecnica · harness claude · aprobar:tecnica, mergear, cerrar

## PMs (una línea y un buzón cada uno)

| PM | Línea | Buzón | Ámbito |
|---|---|---|---|
| PM-calidad | `dream-f1, etiqueta-accion, harness-matriz … (+70)` | `inbox/PM-calidad.md` | «lanzalo como una épica y que algún po lo dirija» + «apruebo todo» (2026-11-18): archivo … |
| PM-calidad-tests | `calidad-tests, conteo-canarios, costo-fondo … (+34)` | `inbox/PM-calidad-tests.md` | «Eres PM-tests, dueño de la lane calidad-tests (línea pm/calidad-tests abierta sobre main … |
| PM-ejecutable | `ejecutable, wake-puerto, adapters … (+60)` | `inbox/PM-ejecutable.md` | «Solo binario» (2026-11-18, M-3; D-7) + «ah, y tenemos que hacer que funcione en windows … |
| PM-tests | `calidad-piramide, calidad-prosa, calidad-tests-2 … (+34)` | `inbox/PM-tests.md` | Pirámide de tests en `scripts/tests/test_dev_worktree.py`: lógica con `mock.patch`, 1-2 … |
| PM-urgencias | `urgencias, archivo-por-sesion, avisos-viejos … (+40)` | `inbox/PM-urgencias.md` | Sacar los bugs urgentes en orden de lane (MERGE-SIN-REGATE primero, M-26) sin romper … |

## Cómo escalar

1. Dev trabado o decisión fuera de su ticket → su PM por buzón (`[bloqueo]`).
2. Choque entre líneas o duda de diseño → PO; el PO escala al dueño vía portavoz.
3. `[decisión-dueño]` o veredicto → solo del dueño (vía portavoz); nadie la inventa.
4. Urgencia (bug validado) → fila de urgencias, el PM avisa al PO.

## Decisiones vigentes

- Arquitectura: núcleo agnóstico y un puerto de harness (M-1870, M-1877, M-429)
- Bugs en fila propia, separada de las mejoras (M-1056, M-1059)
- candados-ok-sin-dueno-2026-11-20 (M-1265)
- Carpeta `.agent-relay/`: cualquiera que lea el proyecto sabe cómo se trabaja (dueño, 2026-11-20) (carpeta-agent-relay-2026-11-20)
- Ciclo de vida de los devs, agnóstico al harness (dueño, 2026-11-20) (ciclo-vida-agnostico-2026-11-20)
- Configuración de harness y modelo por rol (dueño, 2026-11-20) (configuracion-harness-2026-11-20)
- Control de git sin pagar: hook global + detección en el barrido (dueño, 2026-11-20) (control-git-2026-11-20)
- Despertar sesiones inactivas en cualquier harness — encargo del dueño, 2026-11-18 (despertar-multi-harness-2026-11-18)
- Distribución del ejecutable (dueño, 2026-11-19) (D-11, M-3)
- Dream: métricas de PM y PO, fase 1 (dueño, 2026-11-19) (dream-metricas-pm-po-2026-11-19)
- Bloqueo M-550 y escalamiento al dueño (dueño, 2026-11-19, vía claude) (M-212, M-550)
- Estructura de scripts/ en paquetes por área y el tablero movido por código (estructura-scripts-2026-11-21)
- GATE-NUCLEO reemplaza a GATE-NO-PY (2026-11-20) (M-1284, M-1289)
- Gates: orden de las mejoras, gate rápido/completo y paralelismo (dueño, 2026-11-19) (gates-rapido-completo-2026-11-19)
- Guard agnóstico al harness (dueño, 2026-11-20) (guard-agnostico-2026-11-20)
- Línea obligatoria y paralelismo real (dueño, 2026-11-19, vía claude, M-251) (M-251, M-266, M-295)
- Merge delegado en el veredicto de claude (dueño, 2026-11-19) (merge-delegado-2026-11-19)
- Merge sin ceremonia (dueño, 2026-11-20) (merge-sin-ceremonia-2026-11-20)
- Merge sin volver a pasar el gate cuando no hay solapamiento (merge-sin-regate-2026-11-20)
- Meta del proyecto: agent-relay enseña y hace cumplir buenas prácticas por código (M-1284)
- Núcleo primero: lo común no vive en un adapter (dueño, 2026-11-21 ~13:15) (D-21, M-1864, M-1877)
- PM-OCIOSO (2026-11-20) (M-1381, M-314)
- PM sigue lanzando con PR en revisión (dueño, 2026-11-20, vía claude M-1125) (M-1125)
- El PO es dueño del backlog (dueño, 2026-11-19, vía claude) (M-266, M-274)
- Que ningún PO ni PM pierda de vista lo pendiente (análisis Fable, solo lectura) (M-614)
- Decisiones del dueño (2026-11-19, vía claude) (politica-costos-windows-2026-11-19)
- Política de tests por proyecto (dueño, 2026-11-19) (politica-tests-2026-11-19)
- Propuesta: corte de `dev_worktree.py` (claude, 2026-11-19) — APROBADA por el dueño 2026-11-19 (M-846)
- QTEST-6: diseño aprobado por el dueño (2026-11-19) (qtest6-diseno-2026-11-19)
- Reenvío sin tope de wake + reasignación de POLITICA-TESTS (dueño, 2026-11-19) (M-193, M-221, M-598)
- Revisión de PR en dos partes, en paralelo (M-1063, M-1068)
- Nadie trabaja con la skill desactualizada (dueño, 2026-11-20) (M-1327)
- SKILL-AL-DIA en 3 capas (2026-11-20) (M-1327, M-1352)
- Decisiones del dueño (2026-11-19, vía claude) (tope-cita-lineas-dream-2026-11-19)
- Vigilante de turnos colgados (dueño, 2026-11-19) (vigilante-turnos-2026-11-19)

