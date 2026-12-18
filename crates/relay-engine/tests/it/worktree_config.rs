//! RUST-93B1: the worktree family's config reads answer like the Python did.
//!
//! Parity fixtures mirror `paridad93b1.py` (run before the migration): the
//! same `gestion/inbox` layouts, the same expected mailboxes and topes.
//! Full answers are pinned as inline `insta` snapshots; the broken-config
//! recipes only assert their shape (they carry the tempdir path).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::topes::LINEA_QUIETA_MIN;
use relay_engine::ops_worktree::{buzones, config_valida, topes, SEG_POR_MIN};
use std::path::PathBuf;
use tempfile::TempDir;

const TOML_CONFIG: &str = r#"
merge_autoriza = ["po", "tecnica"]

[roles.po]
buzon = "PO-test"

[roles.tecnica]
buzon = "tec-test"

[topes]
reglas_entrega_s = 45
ocupada_frescura_s = 100
"#;

/// `(guard, gestion, inbox)`; `toml`/`legado` are file contents when present.
fn gestion(toml: Option<&str>, legado: Option<&str>) -> (TempDir, PathBuf, PathBuf) {
    let guard = TempDir::new().unwrap();
    let gestion = guard.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    if let Some(toml) = toml {
        std::fs::create_dir_all(gestion.join(".agent-relay")).unwrap();
        std::fs::write(gestion.join(".agent-relay").join("proyecto.toml"), toml).unwrap();
    }
    if let Some(legado) = legado {
        std::fs::write(gestion.join("umbrales.json"), legado).unwrap();
    }
    (guard, gestion, inbox)
}

#[test]
fn buzones_sin_config_dan_los_historicos() {
    let (_g, _gestion, inbox) = gestion(None, None);
    let mapa = buzones(&inbox).unwrap();
    assert_eq!(mapa.get("po").map(String::as_str), Some("PO"));
    // Dueño 2026-12-18: sin [roles.tecnica], técnica lee el buzón del PO.
    assert_eq!(mapa.get("tecnica").map(String::as_str), Some("PO"));
    assert_eq!(mapa.get("urgencias"), None);
}

#[test]
fn buzones_con_config_leen_los_declarados() {
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    let mapa = buzones(&inbox).unwrap();
    assert_eq!(mapa.get("po").map(String::as_str), Some("PO-test"));
    assert_eq!(mapa.get("tecnica").map(String::as_str), Some("tec-test"));
}

#[test]
fn topes_sin_config_dan_defaults_y_constantes() {
    let (_g, _gestion, inbox) = gestion(None, None);
    let respuesta = topes(&inbox).unwrap();
    assert_eq!(respuesta.ocupada_frescura_s, 900.0);
    assert_eq!(respuesta.reglas_entrega_s, 120.0);
    assert_eq!(SEG_POR_MIN, 60.0);
    assert_eq!(LINEA_QUIETA_MIN, 30.0);
}

#[test]
fn topes_con_config_aplican_toml_y_legado() {
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    let respuesta = topes(&inbox).unwrap();
    assert_eq!(respuesta.ocupada_frescura_s, 100.0);
    assert_eq!(respuesta.reglas_entrega_s, 45.0);
    let (_g, _gestion, inbox) = gestion(None, Some(r#"{"reglas_entrega_s": 33}"#));
    let respuesta = topes(&inbox).unwrap();
    assert_eq!(respuesta.reglas_entrega_s, 33.0);
    assert_eq!(respuesta.ocupada_frescura_s, 900.0);
}

#[test]
fn topes_invalidos_caen_al_default() {
    let toml = "[topes]\nreglas_entrega_s = true\n";
    let (_g, _gestion, inbox) = gestion(Some(toml), None);
    let respuesta = topes(&inbox).unwrap();
    assert_eq!(respuesta.reglas_entrega_s, 120.0);
}

#[test]
fn config_rota_da_receta_en_una_linea() {
    let (_g, _gestion, inbox) = gestion(Some("esto no es toml [[[\n"), None);
    let motivo = config_valida(&inbox).expect("motivo");
    assert!(motivo.contains("TOML roto"), "motivo: {motivo}");
    assert!(!motivo.contains('\n'), "motivo: {motivo}");
    let error = buzones(&inbox).unwrap_err();
    assert!(error.contains("TOML roto"), "error: {error}");
    let error = topes(&inbox).unwrap_err();
    assert!(error.contains("TOML roto"), "topes: {error}");
}

#[test]
fn config_valida_ok_sin_config_y_con_config() {
    let (_g, _gestion, inbox) = gestion(None, None);
    assert_eq!(config_valida(&inbox), None);
    let (_g, _gestion, inbox) = gestion(Some(TOML_CONFIG), None);
    assert_eq!(config_valida(&inbox), None);
}
