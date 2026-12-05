# RUST-31-RUTEO-IDENTIDAD · ruteo, autorización e identidad como capacidad tipada

clase: mejora

**Épica:** epic-rust · **Fase:** F3 · **PM:** lo asigna el PO · **Depende de:** RUST-30-BUZON-OUTBOX

## Problema

La identidad se infiere del entorno: variables heredadas y hash de la skill. Eso es la familia E,
13 bugs (FIRMA-IDENTIDAD-E1, ACK-FANTASMA-CLAUDE, …). Ruteo y autorización están repartidos en
`messaging/routing.py`, `authorization.py`, `identity.py`, `to_owner.py`, `resuelto.py` e
`in_progress.py`.

## Diseño

- La autorización recibe una `Capacidad` (relay-core) y una acción, y devuelve `Permitido | Denegado{receta}`. El rechazo enseña cómo corregir (FIRMA-RECHAZO-SIN-RECETA).
- Las 4 clases autorizadas del reparto de mensajes son un enum.
- El ruteo al dueño (`to_owner`) y los estados «resuelto» y «en curso» pasan a ser eventos del log.
- Mientras el lanzador sea Python, la capacidad se reconstruye desde el registro de sesiones, en un solo lugar: `relay-avisos::identidad::desde_sesion`.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.
- Idioma (D-RUST4, decisión-dueño M-192): todo lo que escriba el dev va en inglés —identificadores, comentarios, docstrings, mensajes de error y de commit, nombres de tests—. Lo ya en main en español lo traduce RUST-IDIOMA o el ticket que toque ese código.

## Criterios

1. Las semillas de la familia E de `MAQUINA-ESTADOS.md` §1 (7 nombres) están como tests de tabla.
2. Ningún `std::env::var` fuera de `relay-core::entorno` (lo verifica grep en un test de workspace).
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 1524 | 499 | 520 | 380 | 5 (~125 líneas) | -998 |

## Files

- `crates/relay-avisos/src/ruteo.rs` (crear)
- `crates/relay-avisos/src/autorizacion.rs` (crear)
- `crates/relay-avisos/src/identidad.rs` (crear)
- `crates/relay-avisos/src/dueno.rs` (crear)
- `crates/relay-avisos/tests/autorizacion.rs` (crear)
- `scripts/messaging/authorization.py` (queda como puente: lo importa Python vivo)
- `scripts/messaging/identity.py` (queda como puente: lo importa Python vivo)
- `scripts/messaging/resuelto.py` (queda como puente: lo importa Python vivo)
- `scripts/messaging/routing.py` (queda como puente: lo importa Python vivo)
- `scripts/messaging/to_owner.py` (queda como puente: lo importa Python vivo)
- `scripts/messaging/in_progress.py` (borrar)
- `scripts/tests/integration/messaging/test_descartado_no_bloquea.py` (borrar: test huérfano, 66 líneas)
- `scripts/tests/test_decision_asistente_cierra.py` (borrar: test huérfano, 54 líneas)
- `scripts/tests/test_ruteo.py` (borrar: test huérfano, 88 líneas)
- `scripts/tests/unit/messaging/test_aviso_obsoleto.py` (borrar: test huérfano, 214 líneas)
- `scripts/tests/unit/messaging/test_avisos_sistema_sin_despertar.py` (borrar: test huérfano, 77 líneas)

## D-228 (2026-12-04, dueño)

Criterio de firma: Neto Python (código) < 0 en la misma PR (`git diff --numstat origin/main...HEAD` sobre `.py` fuera de tests). Borran en la misma PR: `scripts/messaging/authorization.py`, `scripts/messaging/identity.py` (pasan de puente a borrado).
