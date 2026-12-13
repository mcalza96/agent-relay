//! MAPA-MCVIEW-CONFIG: this project's `[mapa]` config keeps mcview active
//! in every slot that names a tool. The core names no tool; this test pins
//! this project's config, not the code, so a future config change cannot
//! silently turn mcview off.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

fn mapa_propio() -> relay_config::proyecto::MapaCfg {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config =
        relay_config::proyecto::leer_estricto(&raiz).expect("own proyecto.toml parses strict");
    config.mapa.expect("[mapa] is declared")
}

/// Criterion: `comando`, `alta`, `consulta`, `duplicados`, every
/// `compactacion` entry that is the mcview one, and `preparar` name
/// mcview. Removing mcview from any of those keys fails here.
#[test]
fn mcview_sigue_activo_en_todas_las_claves_mapa() {
    let mapa = mapa_propio();

    // Normalized through JSON: this file also compiles on `main`, where
    // `comando` is still a plain String (the codegraph-only one), so
    // removing mcview from `comando` fails by assertion there too.
    let comando_json = serde_json::to_value(&mapa.comando).expect("comando serializes");
    let comando: Vec<String> = match comando_json {
        serde_json::Value::String(t) => vec![t],
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    };
    assert!(
        comando.iter().any(|c| c.contains("mcview")),
        "[mapa] comando nombra mcview, tiene: {comando:?}"
    );

    let alta = mapa.alta.as_deref().unwrap_or("");
    assert!(
        alta.contains("mcview"),
        "[mapa] alta nombra mcview, tiene: {alta:?}"
    );

    let consulta = mapa.consulta.as_deref().unwrap_or("");
    assert!(
        consulta.contains("mcview"),
        "[mapa] consulta nombra mcview, tiene: {consulta:?}"
    );

    let duplicados = mapa.duplicados.as_deref().unwrap_or("");
    assert!(
        duplicados.contains("mcview"),
        "[mapa] duplicados nombra mcview, tiene: {duplicados:?}"
    );

    let compactacion: Vec<String> = match &mapa.compactacion {
        Some(relay_config::StrOLista::Texto(t)) => vec![t.clone()],
        Some(relay_config::StrOLista::Lista(l)) => l.clone(),
        None => Vec::new(),
    };
    assert!(
        compactacion.iter().any(|c| c.contains("mcview")),
        "[mapa] compactacion nombra mcview, tiene: {compactacion:?}"
    );

    assert!(
        mapa.preparar.iter().any(|p| p.comando.contains("mcview")),
        "[mapa] preparar nombra mcview, tiene: {:?}",
        mapa.preparar.iter().map(|p| &p.comando).collect::<Vec<_>>()
    );
}
