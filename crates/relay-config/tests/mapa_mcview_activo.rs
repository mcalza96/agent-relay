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

    let comando: Vec<String> = match &mapa.comando {
        relay_config::StrOLista::Texto(t) => vec![t.clone()],
        relay_config::StrOLista::Lista(l) => l.clone(),
    };
    assert!(
        comando.iter().any(|c| c.contains("mcview")),
        "[mapa] comando nombra mcview, tiene: {comando:?}"
    );

    let alta: Vec<String> = match &mapa.alta {
        Some(relay_config::StrOLista::Texto(t)) => vec![t.clone()],
        Some(relay_config::StrOLista::Lista(l)) => l.clone(),
        None => Vec::new(),
    };
    assert!(
        alta.iter().any(|c| c.contains("mcview")),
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

/// BASE-DE-TRABAJO-UNICA: the existence query only applies to files the map
/// provider indexes. mcview indexes the language its own `mcview.toml`
/// declares (`rust` here), so `[entrega.mapas] codigo` names `rs` and a
/// `.toml` never needs an existence query (#2119 was refused over
/// `adapters/orca/adapter.toml`).
#[test]
fn existencia_solo_para_lo_que_mcview_indexa() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mcview = std::fs::read_to_string(raiz.join("mcview.toml")).expect("mcview.toml");
    assert!(
        mcview.contains("language = \"rust\""),
        "mcview.toml declara rust; si cambió, ajusta `codigo`"
    );
    let config =
        relay_config::proyecto::leer_estricto(&raiz).expect("own proyecto.toml parses strict");
    let mapas = config
        .entrega
        .and_then(|e| e.mapas)
        .expect("[entrega.mapas] is declared");
    let codigo: Vec<String> = mapas
        .codigo
        .iter()
        .map(|c| c.trim_start_matches('.').to_ascii_lowercase())
        .collect();
    assert!(codigo.iter().any(|c| c == "rs"), "codigo: {codigo:?}");
    assert!(!codigo.iter().any(|c| c == "toml"), "codigo: {codigo:?}");
}
