//! REGISTRO-TRAS-MERGE E: sin servicio del harness, alarma al PO.
//!
//! PM vivo + servicio caído y head no avisado alarma una vez por caída;
//! ya avisado, sin registro o con servicio activo no alarma. En main estos
//! tests fallan por aserción: la op no existe y `atender` responde `Err`
//! (solo usan `puente::atender`, que ya existe en main).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::puente::atender;
use serde_json::json;

fn carga(avisados: Vec<&str>) -> serde_json::Value {
    json!({
        "op": "harness.alarma",
        "harness": "opencode",
        "registrado": true,
        "servicio": "caido",
        "head": "M-1",
        "avisados": avisados,
    })
}

#[test]
fn caido_y_no_avisado_alarma() {
    let respuesta = atender(&carga(vec![]));
    assert!(
        respuesta.is_ok(),
        "harness.alarma responde en el binario: {respuesta:?}"
    );
    let r = respuesta.unwrap();
    assert_eq!(r["alarmar"], true, "alarma: {r}");
    assert_eq!(r["head"], "M-1");
}

#[test]
fn ya_avisado_no_repite() {
    let respuesta = atender(&carga(vec!["M-1"]));
    assert!(
        respuesta.is_ok(),
        "harness.alarma responde en el binario: {respuesta:?}"
    );
    assert_eq!(respuesta.unwrap()["alarmar"], false);
}

#[test]
fn sin_registro_o_servicio_activo_no_alarma() {
    let mut pedido = carga(vec![]);
    pedido["registrado"] = json!(false);
    let respuesta = atender(&pedido);
    assert!(
        respuesta.is_ok(),
        "harness.alarma responde en el binario: {respuesta:?}"
    );
    assert_eq!(respuesta.unwrap()["alarmar"], false);
    let mut pedido = carga(vec![]);
    pedido["servicio"] = json!("activo");
    let respuesta = atender(&pedido);
    assert!(
        respuesta.is_ok(),
        "harness.alarma responde en el binario: {respuesta:?}"
    );
    assert_eq!(respuesta.unwrap()["alarmar"], false);
}
