//! LIBRO-NULOS: a book row with `null` text or `null` failures reads as empty.
//! On 2026-12-04, 48 rows with `"fallos": null` and one with `"sha": null`
//! made `evidencia.current_green` reject the whole ledger.
#![allow(clippy::expect_used)]

use relay_gate::evidencia::FilaJuez;
use serde_json::json;

#[test]
fn fila_con_nulos_se_lee_vacia() {
    let fila: FilaJuez = serde_json::from_value(json!({
        "resultado": "rojo", "modo": null, "tree": null, "sha": null, "fallos": null
    }))
    .expect("a null field must not reject the row");
    assert_eq!(fila.resultado, "rojo");
    assert!(fila.sha.is_empty() && fila.arbol.is_empty() && fila.modo.is_empty());
    assert!(fila.fallos.is_empty());
}
