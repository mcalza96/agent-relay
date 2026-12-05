# RUST-IDIOMA · superficie pública en inglés con alias en español de solo lectura

clase: mejora

**Épica:** epic-rust · **Fase:** F2 · **PM:** PM-rust · **Depende de:** RUST-22-CORTE-ESCRITOR

## Problema

El dueño aprobó (2026-11-27) que la superficie pública vaya en inglés (crates, módulos, tipos, subcomandos y flags de la CLI, mensajes y config) y la operación diaria en español. El plan no lo recoge y hoy hay 5 crates en español (`relay-avisos`, `relay-pedido`, `relay-reglas`, `relay-tablero`, `relay-motor`) y CLI en español (`pedido transicionar|ver`, `log importar|verificar`, `config mostrar`). Se renombra ahora (~6,5 mil líneas Rust); después sería otro refactor.

## Diseño

- Tabla de equivalencias (única fuente, vive en el candado):
  `relay-avisos→relay-notify`, `relay-pedido→relay-request`, `relay-tablero→relay-board`, `relay-reglas→relay-rules`, `relay-motor→relay-engine`;
  `relay pedido transicionar|ver→relay request transition|show`, `relay log importar|verificar→relay log import|verify`, `relay config mostrar→relay config show`.
- `cargo rename`-equivalente a mano (Cargo no renombra dirs): mover dirs, `name` en cada `Cargo.toml`, `use`/`mod` en todo `crates/`, `[workspace.members]`.
- Alias en español de SOLO LECTURA y con deprecación en la CLI: los comandos viejos siguen resolviendo al mismo nativo pero imprimen aviso de deprecación a stderr (los puentes Python y costos los llaman; se retiran en RUST-94).
- Actualiza los puentes (`core/rust_puente.py::llamar`) y `test_cli_baseline` a los nombres nuevos (los alias viejos quedan solo como fallback con aviso).
- Candado nuevo: test que falla si un crate, módulo o subcomando nuevo no está en inglés (lista permitida = tabla + excepciones documentadas), con la tabla de equivalencias como fixture.
- Sin cambio de conducta: paridad `insta` igual (misma salida, distinto nombre de comando).

## Criterios

1. `cargo test --workspace` y clippy/fmt/deny verdes con los nombres nuevos.
2. Cada comando viejo responde igual que el nuevo + aviso de deprecación a stderr.
3. El candado falla ante un `relay-pedido2` o `relay pedidoNuevo` hipotético (test con fixture, no con el árbol real).
4. `test_cli_baseline` verde con los nombres nuevos.

## Medida esperada

| Python borrado (código) | Python borrado (tests) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| 0 | 0 | 0 (renombre) | 60 | 0 | +60 (candado + alias) |

## Files

- `Cargo.toml` (modificar: members)
- `crates/relay-*/Cargo.toml` (renombrar dirs + name)
- `crates/relay-cli/src/main.rs` (modificar: subcomandos nuevos + alias con aviso)
- `crates/relay-cli/src/cmd/*.rs` (renombrar: `pedido*.rs`, `log*.rs`, `config.rs`)
- `scripts/core/rust_puente.py` (modificar: nombres nuevos, fallback viejo con aviso)
- `scripts/tests/test_rust_idioma_presente.py` (crear: delgado, 12 líneas; patrón RUST-10-R3)
- `scripts/tests/unit/test_idioma_ingles.py` (crear: candado + tabla de equivalencias)

- Enmienda PO 2026-12-04 (M-6395, consecuencia directa de los renombres de arriba):
- `Cargo.lock`
- `crates/relay-avisos/Cargo.toml`
- `crates/relay-avisos/src/lib.rs`
- `crates/relay-board/Cargo.toml`
- `crates/relay-board/src/lib.rs`
- `crates/relay-cli/Cargo.toml`
- `crates/relay-cli/src/cmd/config.rs`
- `crates/relay-cli/src/cmd/log.rs`
- `crates/relay-cli/src/cmd/log_verificar.rs`
- `crates/relay-cli/src/cmd/log_verify.rs`
- `crates/relay-cli/src/cmd/pedido.rs`
- `crates/relay-cli/src/cmd/pedido_plano.rs`
- `crates/relay-cli/src/cmd/request.rs`
- `crates/relay-cli/src/cmd/request_payload.rs`
- `crates/relay-cli/tests/enrutador.rs`
- `crates/relay-engine/Cargo.toml`
- `crates/relay-engine/src/lib.rs`
- `crates/relay-gate/Cargo.toml`
- `crates/relay-harness/Cargo.toml`
- `crates/relay-motor/Cargo.toml`
- `crates/relay-motor/src/lib.rs`
- `crates/relay-notify/Cargo.toml`
- `crates/relay-notify/src/lib.rs`
- `crates/relay-pedido/Cargo.toml`
- `crates/relay-pedido/src/lib.rs`
- `crates/relay-reglas/Cargo.toml`
- `crates/relay-reglas/src/lib.rs`
- `crates/relay-request/Cargo.toml`
- `crates/relay-request/src/lib.rs`
- `crates/relay-rules/Cargo.toml`
- `crates/relay-rules/src/lib.rs`
- `crates/relay-tablero/Cargo.toml`
- `crates/relay-tablero/src/lib.rs`
- `scripts/tests/integration/cli/test_cli_baseline.py`

- Enmienda PO 2026-12-04 (M-201, consecuencia directa de los renombres: el gate arma `-p <crate>` desde `git diff --name-only`, que incluye dirs borrados):
- `.agent-relay/proyecto.toml` (modificar: filtrar los crates que ya no existen en el árbol)
- test del filtro (crear: renombre de crate donde la selección sin el nombre viejo falla sin el filtro)
