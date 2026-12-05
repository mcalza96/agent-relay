# RUST-12-CONFIG · config del proyecto, registro de proyectos y roles en Rust (solo lectura)

clase: mejora

**Épica:** epic-rust · **Fase:** F1 · **PM:** lo asigna el PO · **Depende de:** RUST-10-CORE-TIPOS

## Problema

`core/roles.py` es el archivo con más masa estructural del repo (9,66 %, `mcview_map`): todos le
preguntan «¿este buzón puede X?». Config, umbrales y proyectos se leen en cinco módulos
(`core/config.py`, `core/projects.py`, `core/thresholds.py`, `core/paths.py`, `core/roles.py`).
Los crates siguientes necesitan esa config.

## Diseño

- `relay-config` lee `.agent-relay/proyecto.toml` (con `.scrum.toml` como reserva, igual que hoy), el registro de proyectos y los `[topes]`. Cada default vive en una sola tabla.
- Responde `harness(rol)`, `modelo(rol)` y `puede(capacidad, accion)`.
- Solo lee: el humano escribe la config, así que no hay dos escritores. El Python de config **no se borra aquí**, porque lo siguen usando todos los módulos Python. Se borra en RUST-93A/B.
- Subcomando `relay config mostrar --json`.
- Enmienda dueño M-56 (vale para F1): todo tipo que se lee de disco (`proyecto.toml`, registro de proyectos, `[topes]`, roles) lleva `#[serde(deny_unknown_fields)]`: un campo desconocido o mal escrito falla al leer, no pasa en silencio. Esos tipos derivan `schemars::JsonSchema` (ya en `[workspace.dependencies]` desde RUST-10) y el workspace publica su JSON Schema versionado en `schemas/relay-config.v1.json`, con un test que falla si el esquema publicado difiere del generado.
- Enmienda dueño M-79 (lint en Rust, vale para F1; este ticket aún no lanzado, así que la absorbe sin tocar vuelo): (1) `cargo fmt --check` como fase del gate: falla el gate si no está formateado (fase en `gate` y en la rama Rust de `gate_entrega`, para que lo atrape la entrega y no solo el merge); (2) en `Cargo.toml` del workspace, tabla `[workspace.lints.clippy]` con `unwrap_used` y `expect_used` = `"deny"` — fuera de tests ni `unwrap` ni `expect` (manejo de errores con `?`/`thiserror`); bajo `#[cfg(test)]` se permite `#[allow(...)]` puntual; cada crate del workspace lleva `[lints] workspace = true` en su `Cargo.toml` (este ticket lo pone en `relay-config` y agrega la línea a `relay-core/Cargo.toml`, creado por RUST-10; si relay-core trae `unwrap`/`expect` fuera de tests se migran en esta PR, mínimo); (3) `cargo-deny` con `deny.toml` (licencias, advisories, duplicados) como fase del `gate` y de la rama Rust de `gate_entrega`. El `clippy -- -D warnings` del gate ya existe (RUST-02) y sigue.

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Cada crate empieza con `#![forbid(unsafe_code)]`. Ningún archivo `.rs` pasa de 400 líneas.
- Errores con `thiserror` dentro de las bibliotecas; `anyhow` solo en `relay-cli`.
- Nada de `std::env`, `$HOME` ni reloj real fuera de `relay-core::entorno`. Reloj, git, gh, procesos y entorno son traits inyectados, con un solo doble común en `relay-core::testkit`.
- Python borrado en la **misma PR**. Si un módulo Python lo sigue importando código Python vivo, queda como **puente**: misma API pública, cuerpo que llama al binario (`core/rust_puente.py::llamar(subcomando, payload) -> dict`). No lleva lógica.
- Paridad de conducta: **antes** de borrar el Python, el dev captura su salida (CLI, archivos derivados, transiciones) sobre fixtures y la guarda como snapshot `insta`. El Rust debe reproducirla. Las diferencias intencionales se listan en la PR.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Snapshot: `relay config mostrar --json` es igual al dict que devuelve hoy Python (capturado en la PR) para la config real copiada a fixture.
2. Un campo desconocido en `proyecto.toml` falla al leer (`deny_unknown_fields`), no pasa en silencio.
3. `schemas/relay-config.v1.json` es igual al esquema generado (`schemars`): el test `esquema` falla si difiere.
4. Un valor inválido en `[topes]` avisa por stderr y cae al default, igual que Python.
5. Lint (M-79): `cargo fmt --check` limpio; `cargo clippy` limpio con `unwrap_used`/`expect_used` denegados fuera de tests; `cargo deny check` limpio con `deny.toml`.
6. Un `unwrap` a propósito en código no-test hace fallar el gate (lo demuestra un diff de prueba en la PR o un test que corre `clippy` sobre un fixture — a elección del dev, barato).
- `cargo clippy --workspace --all-targets -- -D warnings` sale limpio y `cargo test -p <crate del ticket>` pasa.
- Las líneas de test del crate no superan sus líneas de código (`relay lineas --crate <crate>`, o `wc -l` mientras ese subcomando no exista).
- Rust añadido más puentes es menor que el Python borrado (código + tests): neto negativo, medido en la PR.
- `python3 -m unittest scripts/tests/integration/cli/test_cli_baseline.py` sigue verde.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 0 | 0 | 510 | 375 | 0 (~0 líneas) | +885 |

## Files

- `Cargo.toml` (modificar: tabla `[workspace.lints.clippy]` con `unwrap_used`/`expect_used` = `"deny"`; M-79)
- `deny.toml` (crear: licencias, advisories, duplicados; M-79)
- `.agent-relay/proyecto.toml` (modificar: fases `cargo fmt --check` y `cargo deny check` en `gate` y rama Rust de `gate_entrega`; M-79)
- `crates/relay-core/Cargo.toml` (modificar: agregar `[lints] workspace = true`; M-79)
- `crates/relay-config/Cargo.toml` (crear, con `[lints] workspace = true`; M-79)
- `crates/relay-config/src/lib.rs` (crear)
- `crates/relay-config/src/proyecto.rs` (crear)
- `crates/relay-config/src/topes.rs` (crear)
- `crates/relay-config/src/roles.rs` (crear)
- `crates/relay-config/src/registro.rs` (crear)
- `crates/relay-config/tests/paridad.rs` (crear)
- `schemas/relay-config.v1.json` (crear)
- `crates/relay-config/tests/esquema.rs` (crear)
- `crates/relay-cli/src/cmd/config.rs` (crear)
- `scripts/tests/test_rust12_config_presente.py` (crear: delgado, 12 líneas; presencia de `deny.toml` o `[workspace.lints.clippy]` — el check rojo-sin-fix solo ve tests Python; patrón RUST-10-R3)
