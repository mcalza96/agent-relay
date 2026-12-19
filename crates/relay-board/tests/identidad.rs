//! Paridad con Python (RUST-93B4): `board_gate.valores` responde lo que
//! `core.roles` / `core.thresholds` daban a board y gate.
//!
//! La esperada se capturó con (fixture `board_gate_proyecto`, leída desde un
//! subdirectorio para cubrir la subida de `roles._raiz`):
//!
//! ```sh
//! PYTHONPATH=scripts python3 -c "
//! import core.roles as r, core.thresholds as u;
//! print(r.po('SUB')); print(r.buzones_del_rol('SUB')); print(u.leer('SUB')['po_espera_min']); print(u.pendientes_tope_s)"
//! ```
//!
//! que da `PO-JEFE`, `['PO-JEFE', 'tec-1']`, `25`, `None`; sin config da
//! `PO`, `['PO', 'claude']`, `10.0`, `None`.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

fn a_json(v: &relay_board::identidad::Valores) -> serde_json::Value {
    serde_json::json!({
        "po": v.po,
        "buzones": v.buzones,
        "po_espera_min": v.po_espera_min,
        "pendientes_tope_s": v.pendientes_tope_s,
    })
}

fn fixture() -> PathBuf {
    [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        "board_gate_proyecto",
    ]
    .iter()
    .collect()
}

#[test]
fn valores_declarados_igual_que_python() {
    let sub: PathBuf = [fixture().to_str().expect("utf8"), "sub", "carpeta"]
        .iter()
        .collect();
    std::fs::create_dir_all(&sub).expect("subdirectorio de la fixture");
    let valores = relay_board::identidad::valores_en(&sub).expect("la fixture se lee");
    assert_eq!(valores.po, "PO-JEFE");
    assert_eq!(valores.buzones, vec!["PO-JEFE", "tec-1"]);
    assert_eq!(valores.po_espera_min, 25.0);
    assert_eq!(valores.pendientes_tope_s, None);
    insta::assert_snapshot!(serde_json::to_string(&a_json(&valores)).expect("serializa"), @r###"{"buzones":["PO-JEFE","tec-1"],"pendientes_tope_s":null,"po":"PO-JEFE","po_espera_min":25.0}"###);
}

#[test]
fn sin_config_rigen_los_historicos() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let sub = tmp.path().join("sub");
    std::fs::create_dir_all(&sub).expect("subdirectorio");
    let valores = relay_board::identidad::valores_en(&sub).expect("sin config no falla");
    assert_eq!(valores.po, "PO");
    // Dueño 2026-12-18: sin [roles.tecnica], técnica lee el buzón del PO.
    assert_eq!(valores.buzones, vec!["PO"]);
    assert_eq!(valores.po_espera_min, 10.0);
    assert_eq!(valores.pendientes_tope_s, None);
    insta::assert_snapshot!(serde_json::to_string(&a_json(&valores)).expect("serializa"), @r###"{"buzones":["PO"],"pendientes_tope_s":null,"po":"PO","po_espera_min":10.0}"###);
}

#[test]
fn archivo_como_partida_sube_igual() {
    let archivo = fixture().join(".agent-relay").join("proyecto.toml");
    let valores = relay_board::identidad::valores_en(&archivo).expect("el archivo se lee");
    assert_eq!(valores.po, "PO-JEFE");
    assert_eq!(valores.po_espera_min, 25.0);
}
