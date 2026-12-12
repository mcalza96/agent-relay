# RUST-42-COLA-MERGE · cola de merge por árbol fusionado con un intento corriendo o una espera con motivo

clase: mejora

**Épica:** epic-rust · **Fase:** F4 · **PM:** lo asigna el PO · **Depende de:** RUST-41-RUNNER

## Problema

La cola (`gate/queue.py`, 675 líneas, en el tope que rompió #833), el drenador y `dw/fila_merge.py`
deciden contra qué base y en qué orden se mergea. Eso es la familia C2 (26 bugs: base equivocada,
solape, reubicación). I4 exige que EN_COLA_MERGE tenga siempre una corrida en curso o una espera con
motivo.

## Diseño

- La cola es una proyección del log.
- Cada entrada se prueba una vez sobre main + las PRs que tiene adelante (cola anticipada, ya aprobada) y se reubica por fusión, sin rechazo por solape.
- La base de cada corrida es un `ArbolId` explícito (`relay-git`), nunca «main actual» implícito.
- Se portan `queue`, `drain`, `fila_merge`, `dev_drainer`, `worktree/origin` y `dw/evidencia`.
- `relay gate_cola estado|encolar` pasa a ser nativo. `drenar` también, pero sus tests usan el doble de git y jamás el repo real.
- `relay-git` nace aquí con lo mínimo: merge-base, fusión de árbol y hash de árbol, sobre el CLI `git` con salida tipada (decisión D4).

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Proptest de la cola: con cualquier secuencia de encolar/terminar/reubicar, I4 se cumple siempre.
2. Repos fixture (`relay-core::testkit::git`): una PR atrasada sin solape se integra sin sync; con conflicto queda en espera con motivo.
3. `gate/queue.py` deja de existir o queda como puente de menos de 30 líneas.
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 1370 | 2312 | 480 | 360 | 4 (~25 líneas) | -2817 |

## D-228 (2026-12-04, dueño)

Criterio de firma: Neto Python (código) < 0 en la misma PR. Borran en la misma PR: `scripts/gate/queue.py`, `scripts/gate/drain.py`, `scripts/worktree/origin.py`, `scripts/dw/fila_merge.py`, `scripts/dw/evidencia.py`, `scripts/launcher/dev_drainer.py` (pasan de puente a borrado).

## Decisión del PO (2026-12-04, M-6513 → opción a)

Alcance recortado: Rust de cola/git/evidencia + puentes de queue/evidence/merge_row/origin con la lógica de estado en el binario. `ejecutar` y `_avisar` se mueven tal cual a `scripts/gate/queue_exec.py` (llaman a close.* que sigue en Python hasta F6). `gate_status.py` y `vigil_alarms.py` quedan fuera (tienen lógica viva). Los tests de la lista «borrar» solo se borran si su conducta queda cubierta por un test de Rust nombrado; cada uno va en el reporte como `test borrado → test Rust que lo reemplaza` (el PO firma `--candados-ok` con ese reemplazo). Un test que ejercita lógica que sigue en Python se queda. D-228/D-237 siguen: neto de Python código < 0 y tests < 0, cada uno.
