//! Vuelca el esquema generado a `schemas/relay-core.v1.json`.
//!
//! Lo nombra el test `esquema`: si cambias los tipos, corres esto y
//! revisas el diff antes de subirlo.

use std::path::PathBuf;

fn ruta() -> PathBuf {
    [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "schemas",
        "relay-core.v1.json",
    ]
    .iter()
    .collect()
}

fn main() {
    let esquema = schemars::schema_for!(relay_core::RelayCoreV1);
    let valor = match serde_json::to_value(&esquema) {
        Ok(valor) => valor,
        Err(error) => {
            eprintln!("volcar_esquema: no genera JSON: {error}");
            std::process::exit(1);
        }
    };
    let texto = match serde_json::to_string_pretty(&valor) {
        Ok(texto) => texto,
        Err(error) => {
            eprintln!("volcar_esquema: no formatea: {error}");
            std::process::exit(1);
        }
    };
    let ruta = ruta();
    if let Err(error) = std::fs::write(&ruta, format!("{texto}\n")) {
        eprintln!("volcar_esquema: no escribe {}: {error}", ruta.display());
        std::process::exit(1);
    }
    println!("volcar_esquema: {}", ruta.display());
}
