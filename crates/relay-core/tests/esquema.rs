#![allow(clippy::expect_used)]
//! El esquema publicado es igual al generado: si difieren, falla.
//!
//! Contrato con lo no-Rust (plugin buzon-relay en TS, guard de opencode).

use std::path::PathBuf;

#[test]
fn esquema_publicado_igual_al_generado() {
    let esquema = schemars::schema_for!(relay_core::RelayCoreV1);
    let generado = serde_json::to_value(&esquema).expect("el esquema genera JSON");
    let ruta: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "schemas",
        "relay-core.v1.json",
    ]
    .iter()
    .collect();
    let texto = std::fs::read_to_string(&ruta).expect("existe schemas/relay-core.v1.json");
    let publicado: serde_json::Value =
        serde_json::from_str(&texto).expect("el publicado es JSON valido");
    assert_eq!(
        generado, publicado,
        "schemas/relay-core.v1.json difiere del generado: \
         regenera con el ejemplo volcar_esquema y revisa el diff"
    );
}
