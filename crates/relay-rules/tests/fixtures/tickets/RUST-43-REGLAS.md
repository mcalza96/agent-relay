# RUST-43-REGLAS · reglas de proceso sobre un Ticket parseado: Files, candados, rojo-sin-fix y prefirma

clase: mejora

**Épica:** epic-rust · **Fase:** F4 · **PM:** lo asigna el PO · **Depende de:** RUST-42-COLA-MERGE

## Problema

Las reglas se aplican parseando texto en varios lugares: `gate/boundary.py` (964 líneas, con
`parse_deuda` idéntico a `core/records.py:965`), `worktree/prefirma.py`, `early_rules.py`,
`pr_boundary.py` y `merge_precheck.py`. Eso es la familia N, 15 bugs (FILES-EN-DIFF, ROJO-IMPORT,
ROJO-PROSA…).

## Diseño

- `relay-reglas::Ticket::parsear(md) -> Result<Ticket>` (files: `Vec<RutaRepo>`, criterios, clase, depende). Es el único parser.
- Las reglas son funciones puras `(Ticket, Diff, Base) -> Vec<Hallazgo>`, con la base explícita: los candados de asserts se cuentan contra la base del intento (CANDADOS-BASE-PR y CANDADOS-REGISTRO-MAIN).
- Rojo-sin-fix con `Base` explícita.
- Las reglas de capas y frontera de Python **no se portan**: en Rust las impone cargo. Siguen vivas en Python hasta RUST-94 para el Python que queda.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Snapshots `insta` del `Ticket` parseado para 10 tickets reales copiados de la gestión, incluidos el formato con `**clase:**` y el formato sin asteriscos.
2. Para 5 diffs fixture, los hallazgos de Rust son iguales a los de Python (capturados en la PR).
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 1719 | 979 | 560 | 420 | 5 (~100 líneas) | -1618 |

## Files

- `crates/relay-reglas/src/lib.rs` (crear)
- `crates/relay-reglas/src/ticket.rs` (crear)
- `crates/relay-reglas/src/files.rs` (crear)
- `crates/relay-reglas/src/candados.rs` (crear)
- `crates/relay-reglas/src/rojo_sin_fix.rs` (crear)
- `crates/relay-reglas/src/prefirma.rs` (crear)
- `crates/relay-reglas/tests/snapshots.rs` (crear)
- `crates/relay-reglas/tests/fixtures/tickets/` (crear)
- `scripts/gate/boundary.py` (queda como puente: lo importa Python vivo)
- `scripts/worktree/early_rules.py` (queda como puente: lo importa Python vivo)
- `scripts/worktree/merge_precheck.py` (queda como puente: lo importa Python vivo)
- `scripts/worktree/pr_boundary.py` (queda como puente: lo importa Python vivo)
- `scripts/worktree/prefirma.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/failures.py` (borrar: puente de un ticket anterior que ya nadie importa)
- `scripts/tests/arbol_real.py` (borrar: test huérfano, 59 líneas)
- `scripts/tests/integration/gate/test_frontera_base_comun.py` (borrar: test huérfano, 131 líneas)
- `scripts/tests/integration/gate/test_frontera_mismo_arbol.py` (borrar: test huérfano, 103 líneas)
- `scripts/tests/integration/gate/test_tope_al_mergear.py` (borrar: test huérfano, 133 líneas)
- `scripts/tests/test_cola_minima.py` (borrar: test huérfano, 74 líneas)
- `scripts/tests/test_frontera_movidos.py` (borrar: test huérfano, 31 líneas)
- `scripts/tests/test_regla_arbol_puente.py` (borrar: test huérfano, 76 líneas)
- `scripts/tests/unit/gate/test_frontera_cero_capa.py` (borrar: test huérfano, 140 líneas)
- `scripts/tests/unit/gate/test_gate_nucleo.py` (borrar: test huérfano, 54 líneas)
- `scripts/tests/unit/gate/test_refactor_no_crece.py` (borrar: test huérfano, 61 líneas)
- `scripts/tests/unit/gate/test_tiempos_junit.py` (borrar: test huérfano, 117 líneas)

## D-228 (2026-12-04, dueño)

Criterio de firma: Neto Python (código) < 0 en la misma PR. Borran en la misma PR: `scripts/gate/boundary.py`, `scripts/worktree/prefirma.py`, `scripts/worktree/early_rules.py`, `scripts/worktree/merge_precheck.py`, `scripts/worktree/pr_boundary.py` (pasan de puente a borrado).
