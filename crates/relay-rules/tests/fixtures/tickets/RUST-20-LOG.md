# RUST-20-LOG · registro de eventos SQLite WAL con escritor único y proyección del pedido

clase: mejora

**Épica:** epic-rust · **Fase:** F2 · **PM:** lo asigna el PO · **Depende de:** RUST-11-CORE-TABLA, RUST-12-CONFIG

## Problema

El estado se escribe hoy en 282 sitios de 75 módulos. `transicionar` toma `launch_lock`, pero
`escribir_estado` no (`worktree/transition.py:137`). El aviso posterior se traga con
`except Exception: pass` (`worktree/transition.py:131-134`).

## Diseño

- `relay-log` abre `<raíz de inbox>/.relay/eventos.db` en modo WAL.
- Tablas: `eventos(id INTEGER PRIMARY KEY AUTOINCREMENT, pedido, intento, tipo, datos JSON, actor, ts, origen UNIQUE)`, `pedidos` (proyección) y `outbox(clave UNIQUE, destinatario, cuerpo, entregado_ts)`.
- `fn registrar(evento) -> Result<Transicion>`:
  - abre `BEGIN IMMEDIATE`, lee la proyección y llama a `relay_core::aplicar`;
  - si hay rechazo, hace rollback y devuelve el error;
  - si no, inserta el evento, actualiza la proyección y, en la **misma transacción**, inserta en outbox los efectos de aviso con `INSERT OR IGNORE`.
- Ningún otro crate escribe en la base.
- Subcomandos `relay pedido transicionar --id ID --a ESTADO [--datos JSON] [--esperado JSON]` y `relay pedido ver --id ID --json`.
- `--esperado` conserva la semántica de `_esperado` de Python: si el recibo cambió, falla con el mismo mensaje.
- Semilla del reloj del check (M-26/M-95, BUGS.md): el check necesita su evento propio — con FONDO-A-EVENTOS el fondo sale tras una vuelta y el check se para (~1 h). El diseño reserva el tipo de evento para el latido del check (p. ej. `check.tick` o fuente `reloj` en `eventos`), de modo que el check nunca dependa de las vueltas del fondo; el consumo de ese evento lo cierra RUST-22.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Dos procesos que registran a la vez no pierden eventos ni dejan una proyección inconsistente (test con 2 hilos × 500 eventos).
2. Un rechazo de la tabla no deja ninguna fila nueva.
3. Matar el proceso a mitad de `registrar` no deja estado parcial (la transacción se revierte).
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 0 | 0 | 460 | 375 | 0 (~0 líneas) | +835 |

## Files

- `crates/relay-log/src/lib.rs` (crear)
- `crates/relay-log/src/esquema.rs` (crear)
- `crates/relay-log/src/registrar.rs` (crear)
- `crates/relay-log/src/proyeccion.rs` (crear)
- `crates/relay-log/tests/concurrencia.rs` (crear)
- `crates/relay-cli/src/cmd/pedido.rs` (crear)
- `scripts/tests/test_rust20_log_presente.py` (crear: delgado, 12 líneas; presencia de `fn registrar` en `registrar.rs` — el check rojo-sin-fix solo ve tests Python; patrón RUST-10-R3)
