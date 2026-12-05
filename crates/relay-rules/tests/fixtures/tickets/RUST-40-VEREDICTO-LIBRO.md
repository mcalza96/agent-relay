# RUST-40-VEREDICTO-LIBRO · veredicto del gate como tipo con atribución, y libro como eventos

clase: mejora

**Épica:** epic-rust · **Fase:** F4 · **PM:** PM-rust · **Depende de:** — (ola paralela post-RUST-22, M-141)

## Problema

`resultado` tiene 13 valores en `gates.jsonl` para 3 veredictos reales. El campo `atribucion` no
está en ninguna de las 5 381 filas: cada lector recalcula si el rojo es del head o de la base
(familia C, 38 bugs; MERGE-CIERRE-NO-ROJO tuvo 4 PRs mergeadas).

## Diseño

- `enum Veredicto{Verde, Rojo{atribucion: Head|Base|Ambos, tests: Vec<TestId>}, SinVeredicto{causa}}`.
- `Origen{Corrida, Cache{de: ArbolId}, Incremental{seleccion}}` es aparte: «cache» y «ok-incremental» dejan de ser resultados.
- Mapeo total de los 13 valores viejos.
- El libro pasa a ser eventos `GateTerminado{arbol, veredicto, origen}`. relay-log proyecta `gates.jsonl` con filas livianas para los lectores Python que quedan.
- Se portan `gate_status`, `failures`, `red`, `comando_rojo`, `rerun` y `ratchet`.
- Semillas: los 25 nombres de la familia C de `MAQUINA-ESTADOS.md` §1.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.
- Idioma (D-RUST4, decisión-dueño M-192): todo lo que escriba el dev va en inglés —identificadores, comentarios, docstrings, mensajes de error y de commit, nombres de tests—. Lo ya en main en español lo traduce RUST-IDIOMA o el ticket que toque ese código.

## Criterios

1. El mapeo cubre los 13 valores de `resultado` presentes en `gates.jsonl` (fixture con uno por valor).
2. Todo `Rojo` persistido lleva `atribucion`. Un test lo intenta sin atribución y no compila: es un doc-test `compile_fail`.
3. Las 25 semillas C pasan.
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 1095 | 216 | 420 | 320 | 4 (~100 líneas) | -471 |

## Files

- `crates/relay-gate/src/lib.rs` (crear)
- `crates/relay-gate/src/veredicto.rs` (crear)
- `crates/relay-gate/src/libro.rs` (crear)
- `crates/relay-gate/src/fallos.rs` (crear)
- `crates/relay-gate/src/ratchet.rs` (crear)
- `crates/relay-gate/tests/veredicto.rs` (crear)
- `crates/relay-gate/tests/semillas_c.rs` (crear)
- `scripts/gate/failures.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/gate_status.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/red.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/rerun.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/comando_rojo.py` (borrar)
- `scripts/gate/ratchet.py` (borrar)
- `scripts/tests/integration/gate/test_trinquete.py` (borrar: test huérfano, 117 líneas)
- `scripts/tests/unit/gate/test_junit_subtest.py` (borrar: test huérfano, 99 líneas)
