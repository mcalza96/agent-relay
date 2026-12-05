# RUST-24-BORRA-PYTHON · cada PR de epic-rust borra su Python o declara el puente

clase: bug
clase-validada: PO

**Épica:** epic-rust · **Fase:** F2 · **PM:** PM-rust · **Depende de:** — ([decisión-dueño] M-165: adelantar sin esperar a RUST-23-LEGACY-VOCABULARIO; Files sin choque)

## Problema

El plan (PLAN.md §2, «cada PR borra su Python en la misma PR») no se cumple: los tests Python subieron de 4327 a 4631 durante la migración, sin ningún borrado. Cada ticket suma Rust sin retirar el legado que reemplaza y la superficie crece en vez de reducirse (contra D-RUST0: net reduce).

## Diseño

A) Chequeo en `register_pr` (`scripts/worktree/register.py`, junto a `_exigir_frontera` y rojo-sin-fix: mismo chokepoint, una PR por pedido):
- Dato, no código: la tabla «Legado → Destino» de PLAN §2.2 pasa a un JSON versionado (p. ej. `scripts/worktree/tabla_legado_destino.json`) con filas `{legado, destino, ticket}`. Agnóstico: el mismo dato lo consumirá `relay-pedido` (RUST-60/68) sin retraducir.
- Si el diff de la PR toca un módulo `legado` de la tabla, la PR debe borrar ese Python y sus tests o declarar en el ticket `queda como puente: <motivo>`; si no, `register_pr` rechaza con un mensaje que diga qué borrar (rutas exactas). **Alcance (decisión claude M-175 sobre #1048): el chequeo corre solo si el ticket del pedido es de epic-rust** (ruta `epic-rust/tickets/...` o fila en `epic-rust/STATUS.md`); una PR de otra épica que toca un legado pasa sin borrar ni declarar puente.
- Excepciones vigentes que el chequeo conoce (no rechaza): `transition.py` + `state_store.py` → RUST-67/RUST-94 (M-135/M-136); filas de la tabla marcadas `quedan` (adapters `gate/python_*`, `adapters/**/*.js`, `*.sh`); puentes declarados en el ticket.

B) Puesta al día en la misma PR: borrar el Python y los tests de lo ya migrado (RUST-22 y anteriores) que sigue vivo, con la lista medida en el reporte (módulos y tests antes y después, líneas por archivo). Método: inventario contra la tabla dato; cada borrado con paridad (el destino Rust ya cubre la conducta, con sus tests verdes).

**Reglas comunes de la migración** (detalle en `/Users/mcalzadilla/agent-relay-gestion/epic-rust/PLAN.md` §6.0):
- Python modificado en la **misma PR**; sin lógica nueva fuera del chequeo y los borrados.
- Sin cambio de conducta: lo borrado ya está cubierto por el destino Rust.
- Prohibido en tests y en la sesión: correr la suite completa, `gate_cola drenar/avanzar`, `barrido --fondo/--kick` o `launchctl kickstart`, y tocar datos reales. Las fixtures se copian a `tempdir`.

## Criterios

1. Test rojo-sin-chequeo: una PR de epic-rust que toca un `legado` sin borrarlo ni declararlo es rechazada por `register_pr` con el mensaje que dice qué borrar (test del rechazo en verde). Una PR de otra épica que toca un `legado` pasa (test en verde, M-175).
2. El conteo de tests Python baja en la puesta al día (número antes/después en el reporte; el gate lo confirma). **Decisión PM-rust 2026-12-03:** aceptado sin borrados (4558→4562, solo +4 tests del ticket): contra la tabla medida ningún módulo vivo cumple «destino Rust cubre la conducta + cero importadores + sin ticket dueño»; forzar un borrado rompería conducta o invadiría tickets dueños (RUST-67/94 para el lector; el resto cae con sus dueños). El valor que entra es el chequeo (candado: la cuenta ya no puede subir sin borrar o declarar puente); la puesta al día queda como deuda de los tickets dueños, vigilada por este chequeo.
3. Gate verde (Python afectados + Rust del workspace si toca `crates/`; este ticket no toca `crates/` salvo que la puesta al día lo exija, y entonces con clippy/fmt/deny).
4. Test Python delgado del chequeo (patrón RUST-10-R3: en head pasa, en base falla).

## Medida esperada

| Python borrado (código, estimado) | Python borrado (tests, estimado) | Rust añadido (código, estimado) | Rust (tests, estimado) | Puentes que quedan | Neto |
|---|---|---|---|---|---|
| ~600 | ~400 | 0 | ~60 (chequeo + rechazo) | tabla dato + puentes declarados | negativo (a medir por el dev) |

## Files

- `scripts/worktree/tabla_legado_destino.json` (crear: dato con la tabla §2.2 + excepciones M-135/M-136 y `quedan`)
- `scripts/worktree/register.py` (modificar: chequeo en `register_pr` + mensaje con qué borrar)
- `scripts/tests/unit/worktree/test_registrar_borra_o_puente.py` (crear: PR que toca legado sin borrar → rechazo con rutas; con borrado → pasa; con `queda como puente` → pasa; PR de otra épica que toca legado → pasa sin borrar, M-175)
- `scripts/tests/test_rust24_borra_python.py` (crear: delgado, ~12 líneas; el chequeo existe y la tabla es dato)
- Borrados de la puesta al día (los lista el dev contra la tabla; nunca `transition.py`/`state_store.py` ni `rust_puente.py` sin su ticket dueño)
