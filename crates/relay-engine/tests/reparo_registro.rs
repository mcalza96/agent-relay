//! REGISTRO-TRAS-MERGE B/C: la reparación del registro vive en el binario.
//!
//! Una sesión acreditada (registro o recibo de su pedido) con hash viejo se
//! repara a los roles con hash actual; sin acreditación no se toca. En main
//! estos tests fallan por aserción: la op no existe y `atender` responde
//! `Err` (solo usan `puente::atender`, que ya existe en main).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::puente::atender;
use serde_json::{json, Value};

fn carga() -> Value {
    json!({
        "op": "registro.reparar",
        "hash": "nuevo",
        "propio": "opencode",
        "registro": {"PM-rust": {"harness": "opencode", "id": "s1"}},
        "recibos": [{"session": "d7"}],
        "filas": [
            {"sesion": "s1", "rol": "pm", "hash": "viejo", "buzon": "PM-rust"},
            {"sesion": "d7", "rol": "dev", "hash": "viejo", "buzon": "PM-rust"},
            {"sesion": "s9", "rol": "pm", "hash": "viejo", "buzon": "PM-rust"},
        ],
        "declarados": {"PM-rust": ["pm"]},
        "candidatas": [
            {"sesion": "s1", "buzon": "PM-rust"},
            {"sesion": "d7", "buzon": "PM-rust"},
            {"sesion": "s9", "buzon": "PM-rust"},
        ],
    })
}

fn repara(respuesta: &Value) -> Vec<(String, String)> {
    respuesta["reparar"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            (
                r["sesion"].as_str().unwrap_or("").to_string(),
                r["rol"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

#[test]
fn acreditadas_se_reparan_la_intrusa_no() {
    let respuesta = atender(&carga());
    assert!(
        respuesta.is_ok(),
        "registro.reparar responde en el binario: {respuesta:?}"
    );
    let hechas = repara(&respuesta.unwrap());
    assert!(
        hechas.contains(&("s1".to_string(), "pm".to_string())),
        "la sesión del registro se repara: {hechas:?}"
    );
    assert!(
        hechas.contains(&("d7".to_string(), "dev".to_string())),
        "la sesión del recibo se repara: {hechas:?}"
    );
    assert!(
        hechas.contains(&("s9".to_string(), "pm".to_string())),
        "la fila viva del mismo buzón se repara sola con el hash nuevo: {hechas:?}"
    );
}

#[test]
fn hash_vigente_no_pide_reparacion() {
    let mut pedido = carga();
    pedido["hash"] = json!("viejo");
    let respuesta = atender(&pedido);
    assert!(
        respuesta.is_ok(),
        "registro.reparar responde en el binario: {respuesta:?}"
    );
    // s1 y d7 ya están vigentes; s9 no está acreditada: nada que reparar.
    assert_eq!(repara(&respuesta.unwrap()), Vec::new());
}

#[test]
fn acreditada_sin_filas_se_da_de_alta() {
    let mut pedido = carga();
    pedido["filas"] = json!([]);
    let respuesta = atender(&pedido);
    assert!(
        respuesta.is_ok(),
        "registro.reparar responde en el binario: {respuesta:?}"
    );
    let hechas = repara(&respuesta.unwrap());
    assert!(
        hechas.contains(&("s1".to_string(), "pm".to_string())),
        "sin filas se da de alta con el rol declarado: {hechas:?}"
    );
    assert!(
        !hechas.iter().any(|(s, _)| s == "s9"),
        "sin filas y sin acreditación no se inventa nada: {hechas:?}"
    );
}
