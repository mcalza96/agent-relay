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
    assert_eq!(valores.buzones, vec!["PO", "claude"]);
    assert_eq!(valores.po_espera_min, 10.0);
    assert_eq!(valores.pendientes_tope_s, None);
    insta::assert_snapshot!(serde_json::to_string(&a_json(&valores)).expect("serializa"), @r###"{"buzones":["PO","claude"],"pendientes_tope_s":null,"po":"PO","po_espera_min":10.0}"###);
}

#[test]
fn archivo_como_partida_sube_igual() {
    let archivo = fixture().join(".agent-relay").join("proyecto.toml");
    let valores = relay_board::identidad::valores_en(&archivo).expect("el archivo se lee");
    assert_eq!(valores.po, "PO-JEFE");
    assert_eq!(valores.po_espera_min, 25.0);
}

#[test]
fn roles_valores_igual_que_python() {
    let sub: PathBuf = [fixture().to_str().expect("utf8"), "sub", "carpeta"]
        .iter()
        .collect();
    std::fs::create_dir_all(&sub).expect("subdirectorio de la fixture");
    let buzones = ["PO-JEFE", "tec-1", "nadie"]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let v = relay_board::identidad::valores_roles_en(&sub, &buzones, &["dev".to_string()])
        .expect("la fixture se lee");
    assert_eq!(v.po, "PO-JEFE");
    assert_eq!(v.tecnica, "tec-1");
    assert_eq!(v.roles_de["PO-JEFE"], vec!["po"]);
    assert_eq!(v.roles_de["tec-1"], vec!["tecnica"]);
    assert!(v.roles_de["nadie"].is_empty());
    assert_eq!(v.harness["dev"], None);
    assert_eq!(v.modelo["dev"], None);
    assert!(v.es_pm["PO-JEFE"]);
    assert!(!v.es_pm["tec-1"]);
    assert!(!v.es_pm["nadie"]);
    insta::assert_snapshot!(serde_json::to_string(&serde_json::json!({
        "po": v.po, "tecnica": v.tecnica, "roles_de": v.roles_de,
        "harness": v.harness, "modelo": v.modelo, "es_pm": v.es_pm,
    })).expect("serializa"), @r###"{"es_pm":{"PO-JEFE":true,"nadie":false,"tec-1":false},"harness":{"dev":null},"modelo":{"dev":null},"po":"PO-JEFE","roles_de":{"PO-JEFE":["po"],"nadie":[],"tec-1":["tecnica"]},"tecnica":"tec-1"}"###);
}

#[test]
fn roles_valores_sin_config_rigen_historicos() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let v = relay_board::identidad::valores_roles_en(
        tmp.path(),
        &["PO".to_string()],
        &["dev".to_string()],
    )
    .expect("sin config no falla");
    assert_eq!((v.po.as_str(), v.tecnica.as_str()), ("PO", "claude"));
    assert_eq!(v.roles_de["PO"], vec!["po"]);
    assert!(v.es_pm["PO"]);
    assert_eq!(v.harness["dev"], None);
}
