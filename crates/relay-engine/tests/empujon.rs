//! REGISTRO-TRAS-MERGE D: el motor empuja al PM inactivo con trabajo.
//!
//! Inactivo más del umbral, sin mensajes sin leer y con un lanzable recibe
//! un solo empujón; con el tope alcanzado, no. En main estos tests fallan
//! por aserción: la op no existe y `atender` responde `Err` (solo usan
//! `puente::atender`, que ya existe en main).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::puente::atender;
use serde_json::json;

fn carga(intentos: u64) -> serde_json::Value {
    json!({
        "op": "empujon.decidir",
        "buzon": "PM-x",
        "sin_leer": false,
        "inactivo_s": 3600.0,
        "lanzables": 1,
        "en_curso": 0,
        "intentos": intentos,
    })
}

#[test]
fn inactivo_con_lanzable_recibe_un_empujon() {
    let respuesta = atender(&carga(0));
    assert!(
        respuesta.is_ok(),
        "empujon.decidir responde en el binario: {respuesta:?}"
    );
    let r = respuesta.unwrap();
    assert_eq!(r["empujar"], true, "empuja: {r}");
    assert_eq!(r["buzon"], "PM-x");
}

#[test]
fn con_el_tope_alcanzado_no_hay_empujon() {
    let respuesta = atender(&carga(3));
    assert!(
        respuesta.is_ok(),
        "empujon.decidir responde en el binario: {respuesta:?}"
    );
    let r = respuesta.unwrap();
    assert_eq!(r["empujar"], false, "tope alcanzado: {r}");
}

#[test]
fn con_sin_leer_no_hay_empujon() {
    let mut pedido = carga(0);
    pedido["sin_leer"] = json!(true);
    let respuesta = atender(&pedido);
    assert!(
        respuesta.is_ok(),
        "empujon.decidir responde en el binario: {respuesta:?}"
    );
    assert_eq!(respuesta.unwrap()["empujar"], false);
}
