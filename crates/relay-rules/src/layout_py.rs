//! Reads `scripts/core/layout.py`'s `MODULES` table without running Python
//! (RUST-66 B, the presign's module map; ports `prefirma._ruta_modulo`).

use std::collections::BTreeMap;

use crate::pylit::{asignaciones, literal, Expr};

/// `{dotted module: repo path}` from the `MODULES = {name: (package, module)}`
/// table; rows that are not two string literals are skipped.
#[must_use]
pub fn modulos(fuente: &str) -> BTreeMap<String, String> {
    let mut salida = BTreeMap::new();
    for (objetivos, valor, _) in asignaciones(fuente) {
        let (true, Expr::Dict(pares)) = (objetivos.iter().any(|o| o == "MODULES"), valor) else {
            continue;
        };
        for (clave, fila) in pares {
            let Some(nombre) = clave.as_ref().and_then(literal) else {
                continue;
            };
            if let Expr::Seq('(', partes) = fila {
                if let [Some(paquete), Some(modulo)] =
                    [partes.first(), partes.get(1)].map(|p| p.and_then(literal))
                {
                    salida.insert(nombre, format!("scripts/{paquete}/{modulo}.py"));
                }
            }
        }
    }
    salida
}
