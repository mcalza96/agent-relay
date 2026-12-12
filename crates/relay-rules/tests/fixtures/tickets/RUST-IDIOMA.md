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
- Actualiza los puentes (`core/puente.py::llamar`) y `test_cli_baseline` a los nombres nuevos (los alias viejos quedan solo como fallback con aviso).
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
