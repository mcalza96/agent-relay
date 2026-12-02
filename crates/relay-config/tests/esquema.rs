//! El esquema publicado es igual al generado: si difieren, falla.
//!
//! Contrato con lo no-Rust, igual que `relay-core/tests/esquema.rs`.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

#[test]
fn esquema_publicado_igual_al_generado() {
    let esquema = schemars::schema_for!(relay_config::RelayConfigV1);
    let generado = serde_json::to_value(&esquema).expect("el esquema genera JSON");
    let ruta: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "schemas",
        "relay-config.v1.json",
    ]
    .iter()
    .collect();
    let texto = std::fs::read_to_string(&ruta).expect("existe schemas/relay-config.v1.json");
    let publicado: serde_json::Value =
        serde_json::from_str(&texto).expect("el publicado es JSON valido");
    assert_eq!(
        generado, publicado,
        "schemas/relay-config.v1.json difiere del generado: \
         regenera con `cargo test -p relay-config --test esquema volcar -- --ignored` \
         y revisa el diff"
    );
}

/// Regenerar el esquema a propósito (no corre en el gate): escribe
/// `schemas/relay-config.v1.json`; revisa el diff antes de subirlo.
#[test]
#[ignore = "escribe el esquema; correlo a proposito con --ignored"]
fn volcar() {
    let esquema = schemars::schema_for!(relay_config::RelayConfigV1);
    let generado = serde_json::to_value(&esquema).expect("el esquema genera JSON");
    let texto = serde_json::to_string_pretty(&generado).expect("el esquema formatea");
    let ruta: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "schemas",
        "relay-config.v1.json",
    ]
    .iter()
    .collect();
    std::fs::write(&ruta, format!("{texto}\n")).expect("escribe el esquema");
}
