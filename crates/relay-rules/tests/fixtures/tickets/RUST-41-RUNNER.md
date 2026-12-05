# RUST-41-RUNNER · runner del gate agnóstico al lenguaje con entorno limpio y salida por corrida

clase: mejora

**Épica:** epic-rust · **Fase:** F4 · **PM:** lo asigna el PO · **Depende de:** — (RUST-40 dropped, M-251; este ticket absorbe su veredicto y su libro)

## Herencia de RUST-40 (M-251)

RUST-40 se cerró como dropped: su `red_command.rs` era un gemelo sin llamador (M-218) y
sin él no quedaba Rust que cumpliera la regla. Este ticket trae lo que sí cumple M-218
de aquel trabajo (commits `d9541a1c` R1 y parche `epic-rust/prompts/RUST-40-R2-pendiente.patch`,
todo ya en inglés):

- `crates/relay-gate/src/verdict.rs` + `crates/relay-gate/tests/verdict.rs` (R2: inglés,
  96 líneas, por propiedades) y `crates/relay-gate/src/book.rs` + `tests/seeds_c.rs`
  (25 semillas C): entran porque en esta misma PR se mueven sus llamadores al puente
  y se borra el Python que reemplazan (M-218 a+b).
- En la misma PR, mover los usos de veredicto/libro en `scripts/gate/queue.py`,
  `scripts/gate/runner.py` y `scripts/gate/register.py` al puente
  (`relay gate --payload-json`, mismo contrato que RUST-22). `queue.py` sigue vivo
  (su porte es RUST-42); solo su uso de veredicto/libro pasa por el puente.
- Borrar el Python que `verdict`/`book` reemplazan. El dev lo inventaría contra el
  §Qué se hizo del reporte `epic-rust/reports/RUST-40-VEREDICTO-LIBRO.md` (R1) y la regla
  M-218: lo que no tenga llamador movido ni Python borrado, sale también.

Neto objetivo: plan RUST-40 (−471) + plan RUST-41 (−2558) = **−3029**. La deuda de RUST-40
(+N si la hubiera) ya quedó anotada aquí: este neto la cubre.

## Problema

Las variables del gate llegaban a los subprocesos de los tests (GATE-ENTORNO-LIMPIO). Dos gates
compartían salida (GATE-SALIDA-POR-HILO) y una instantánea de la skill (INSTANTANEA-CANDADO-COMPARTIDO).
`gate/runner.py` tiene 927 líneas y `_suite_vacia` está muerta (verificado: `MODULOS.md` §1.5).

## Diseño

- El runner ejecuta los comandos de `proyecto.toml` (`gate`, `gate_entrega`, `gate_reglas`) en el worktree del árbol, con `env_clear()` y una lista permitida explícita.
- La salida queda en `.sesiones/gate/<run-id>/` y el junit se lee con quick-xml.
- Candados con `fs4` por árbol y no globales. `lanes` y `locks` se portan.
- No conoce lenguajes. Los adapters `adapters/gate/python_*.py` siguen siendo comandos externos (decisión del dueño D6).
- No se porta `_suite_vacia`.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Un test que imprime el entorno recibe solo las variables de la lista permitida.
2. Dos corridas simultáneas sobre árboles distintos tienen salidas separadas y no se esperan.
3. El junit de `adapters/gate/python_unittest.py` y el de nextest se leen con el mismo parser.
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 1139 | 2249 | 460 | 320 | 3 (~50 líneas) | -2558 |

## Files

- `crates/relay-gate/src/runner.rs` (crear)
- `crates/relay-gate/src/verdict.rs` (crear, de RUST-40 R1/R2, M-251)
- `crates/relay-gate/src/book.rs` (crear, de RUST-40 R1/R2, M-251)
- `crates/relay-gate/src/junit.rs` (crear)
- `crates/relay-gate/src/candados.rs` (crear)
- `crates/relay-gate/src/carriles.rs` (crear)
- `crates/relay-gate/tests/runner.rs` (crear)
- `scripts/gate/lanes.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/locks.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/runner.py` (queda como puente: lo importa Python vivo)
- `scripts/gate/rerun.py` (borrar: puente de un ticket anterior que ya nadie importa)
- `scripts/tests/integration/gate/test_candados.py` (borrar: test huérfano, 164 líneas)
- `scripts/tests/integration/gate/test_candados_base_pr.py` (borrar: test huérfano, 144 líneas)
- `scripts/tests/integration/gate/test_gate_fases.py` (borrar: test huérfano, 97 líneas)
- `scripts/tests/integration/gate/test_gate_junit_fallos.py` (borrar: test huérfano, 196 líneas)
- `scripts/tests/integration/gate/test_gate_salida_por_hilo.py` (borrar: test huérfano, 288 líneas)
- `scripts/tests/integration/gate/test_rojo_sin_fix_init.py` (borrar: test huérfano, 125 líneas)
- `scripts/tests/integration/gate/test_sync_solo_conflicto.py` (borrar: test huérfano, 70 líneas)
- `scripts/tests/unit/gate/test_conteo_canarios.py` (borrar: test huérfano, 123 líneas)
- `scripts/tests/unit/gate/test_gate_fallos.py` (borrar: test huérfano, 127 líneas)
- `scripts/tests/unit/gate/test_gate_log_fiel.py` (borrar: test huérfano, 202 líneas)
- `scripts/tests/unit/gate/test_gate_ok_con_fallos.py` (borrar: test huérfano, 144 líneas)
- `scripts/tests/unit/gate/test_gate_rojo_con_causa.py` (borrar: test huérfano, 145 líneas)
- `scripts/tests/unit/gate/test_junit_obligatorio.py` (borrar: test huérfano, 108 líneas)
- `scripts/tests/unit/gate/test_rojo_carga_legitima.py` (borrar: test huérfano, 100 líneas)
- `scripts/tests/unit/gate/test_rojo_import_nombre.py` (borrar: test huérfano, 51 líneas)
- `scripts/tests/unit/gate/test_rojo_incremental_mudo.py` (borrar: test huérfano, 165 líneas)
- Enmienda R7 (claude 2026-12-04, D-230; Files por consecuencia directa: candados fuera de boundary.py por R5 y sus llamadores):
  `/Users/mcalzadilla/agent-relay/scripts/gate/lock_scan.py`
  `/Users/mcalzadilla/agent-relay/scripts/core/layout.py`
  `/Users/mcalzadilla/agent-relay/scripts/gate/boundary.py`
  `/Users/mcalzadilla/agent-relay/scripts/sweep/watch.py`
  `/Users/mcalzadilla/agent-relay/scripts/worktree/batch.py`
  `/Users/mcalzadilla/agent-relay/scripts/worktree/prefirma.py`
  `/Users/mcalzadilla/agent-relay/scripts/worktree/register.py`
  `/Users/mcalzadilla/agent-relay/scripts/tests/unit/worktree/test_firma_con_candados_ok.py`
  `/Users/mcalzadilla/agent-relay/scripts/tests/unit/sweep/test_consumidor_cwd_neutro.py`
  `/Users/mcalzadilla/agent-relay/scripts/tests/integration/dist/test_gate_proceso_estable.py`

## M-326 (2026-12-04, dueño)

Un pedido que pasa de R3 y vuelve a fallar lo termina claude. Aplica a este ticket: si R6 sale rojo o devuelto, PM-rust NO lanza R7; avisa con [bloqueo] citando M-326 y claude lo toma sobre la rama del dev.
