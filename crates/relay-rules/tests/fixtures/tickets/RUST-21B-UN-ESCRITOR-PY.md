# RUST-21B-UN-ESCRITOR-PY · todas las escrituras de `inbox/.lanzar/` pasan por una sola función Python

clase: mejora

**Épica:** epic-rust · **Fase:** F2 · **PM:** lo asigna el PO · **Depende de:** RUST-21-IMPORTADOR

## Problema

Además de `worktree/transition.py`, hoy escriben en `inbox/.lanzar/` estos módulos (cuenta de
escrituras por grep): `launcher/launch.py` 18, `wakeup/wake_loop.py` 14, `board/launchable.py` 9,
`wakeup/wake.py` 5, `messaging/launch_queue.py` 5, `sweep/bug_hunt.py` 3, `board/archive.py` 3,
`worktree/close.py` 2, `harness_evidencia.py` 2, `worktree/state.py` 1, `messaging/mailbox.py` 1 y
`core/lecturas.py` 1. Si RUST-22 cortara solo `transicionar`, quedarían dos escritores del mismo dato.

## Diseño

- Es preparación del corte, no un arreglo: no cambia conducta.
- Cada escritura directa de un recibo o sufijo pasa a `transition.transicionar(...)`.
- Las escrituras que no son estado del pedido (`.lanzar/log`, `.aviso-dev`, candados) pasan a `transition.escribir_estado(...)`, que toma el candado.
- Así RUST-22 cambia **un solo punto**.
- Un test nuevo recorre el árbol con `ast` y falla si aparece una escritura en `.lanzar` fuera de `worktree/transition.py`. Se borra en RUST-94.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. El test AST no encuentra escrituras en `.lanzar` fuera de `worktree/transition.py`.
2. Los tests existentes de los módulos tocados siguen verdes. Solo se corren los afectados (`gate_entrega`), nunca la suite completa a mano.
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 0 | 0 | 0 | 60 | 0 (~0 líneas) | +60 |

## Files

- `scripts/tests/unit/worktree/test_un_escritor_lanzar.py` (crear)
- `scripts/launcher/launch.py` (modificar)
- `scripts/wakeup/wake_loop.py` (modificar)
- `scripts/board/launchable.py` (modificar)
- `scripts/wakeup/wake.py` (modificar)
- `scripts/messaging/launch_queue.py` (modificar)
- `scripts/sweep/bug_hunt.py` (modificar)
- `scripts/board/archive.py` (modificar)
- `scripts/worktree/close.py` (modificar)
- `scripts/harness_evidencia.py` (modificar)
- `scripts/worktree/state.py` (modificar)
- `scripts/messaging/mailbox.py` (modificar)
- `scripts/core/lecturas.py` (modificar)
- `scripts/worktree/transition.py` (modificar)
