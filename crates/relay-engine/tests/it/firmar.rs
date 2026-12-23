//! RUST-61: `request.sign` and friends (replaces the decision asserts of
//! `test_aprobaciones.py`, `test_firma_roles_unidos.py`,
//! `test_flujo_pr_canonico.py`, `test_firma_delta.py` and
//! `test_cola_reubica_arbol.py`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_base::firma_ops::{approve, candados_en, candados_stamp, ui};
use relay_engine_base::firmar::{cabeza_ok, doble_firma, politica, rol_firmante};
use serde_json::{json, Map, Value};

const HEAD_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn fila(por: &str, sha: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("pr".to_string(), json!(7));
    m.insert("sha".to_string(), Value::String(sha.to_string()));
    m.insert("por".to_string(), Value::String(por.to_string()));
    m
}

fn fila_sesion(por: &str, sha: &str, harness: &str, sesion: &str) -> Map<String, Value> {
    let mut m = fila(por, sha);
    m.insert("harness".to_string(), Value::String(harness.to_string()));
    m.insert("sesion".to_string(), Value::String(sesion.to_string()));
    m
}

#[test]
fn firmar_otro_head_se_rechaza_con_receta() {
    // Replacement: scripts/tests/unit/worktree/test_flujo_pr_canonico.py::
    // FlujoAprobacionCanonicoTest::test_firmas_del_buzon_quedan_separadas_y_no_autorizan_otro_sha.
    let err = cabeza_ok(Some(HEAD_A), HEAD_B, 3).unwrap_err();
    assert!(err.contains("no es el head registrado"), "{err}");
    assert!(err.contains("sobre el head exacto"), "{err}");
    assert!(cabeza_ok(Some(HEAD_A), HEAD_A, 3).is_ok());
    assert!(cabeza_ok(None, HEAD_B, 3).is_ok());
}

#[test]
fn politica_por_defecto_y_receta() {
    // Replacement: scripts/tests/unit/worktree/test_aprobaciones.py::
    // AprobacionesTest::test_configuracion_ausente_requiere_po.
    assert_eq!(politica(true, None).unwrap(), vec!["po".to_string()]);
    assert_eq!(politica(false, None).unwrap(), vec!["tecnica".to_string()]);
    let err = politica(true, Some(&[])).unwrap_err();
    assert!(err.contains("merge_autoriza debe ser"), "{err}");
    let dup = vec!["po".to_string(), "po".to_string()];
    assert!(politica(true, Some(&dup)).is_err());
    let mala = vec!["inventado".to_string()];
    assert!(politica(true, Some(&mala)).is_err());
}

#[test]
fn rol_del_buzon_y_roles_unidos() {
    // Replacement: scripts/tests/unit/worktree/test_firma_roles_unidos.py::
    // FirmaRolesUnidosTest::test_una_firma_sin_ui_cubre_ambos_roles (role half).
    let req = vec!["po".to_string(), "tecnica".to_string()];
    let ocupados = vec!["po".to_string(), "tecnica".to_string()];
    assert_eq!(rol_firmante(&req, &ocupados).unwrap(), "po");
    let solo_po: Vec<String> = vec!["po".to_string()];
    assert_eq!(rol_firmante(&req, &solo_po).unwrap(), "po");
    let otro = vec!["otro".to_string()];
    assert!(rol_firmante(&req, &otro).is_err());
    // Was test_merge_auto::test_sin_ui_exige_solo_tecnica_y_no_pide_preview
    // (its last half): without UI the PO's signature is not required.
    let sin_ui = vec!["tecnica".to_string()];
    assert_eq!(
        rol_firmante(&sin_ui, &solo_po).unwrap_err(),
        "firma po no exigida por la política de este PR"
    );
}

#[test]
fn doble_firma_del_mismo_actor_se_rechaza() {
    // Replacement: scripts/tests/unit/worktree/test_firma_roles_unidos.py::
    // FirmaRolesUnidosTest::test_doble_firma_del_mismo_actor_sigue_rechazada.
    let ambas = vec!["po".to_string(), "tecnica".to_string()];
    let filas = vec![fila_sesion("po", HEAD_A, "opencode", "ses-1")];
    let err = doble_firma(
        &filas,
        7,
        HEAD_A,
        "tecnica",
        Some(("opencode", "ses-1")),
        &ambas,
    )
    .unwrap_err();
    assert!(err.contains("nunca dos firmas"), "{err}");
    assert!(doble_firma(
        &filas,
        7,
        HEAD_A,
        "tecnica",
        Some(("opencode", "otra")),
        &ambas
    )
    .is_ok());
    assert!(doble_firma(&filas, 7, HEAD_A, "tecnica", None, &ambas).is_ok());
}

/// A signature under a role the policy in force does not require counts for
/// nothing and does not block the required one (2026-12-08, #1302).
#[test]
fn firma_de_rol_no_exigido_no_bloquea_la_exigida() {
    let sin_ui = vec!["tecnica".to_string()];
    let filas = vec![fila_sesion("po", HEAD_A, "claude", "ses-1")];
    assert!(doble_firma(
        &filas,
        7,
        HEAD_A,
        "tecnica",
        Some(("claude", "ses-1")),
        &sin_ui
    )
    .is_ok());
}

#[test]
fn approve_valida_rol_y_sesion() {
    let por = approve(
        7,
        HEAD_A,
        false,
        Some(&["po".to_string(), "tecnica".to_string()]),
        &["po".to_string(), "tecnica".to_string()],
        &[],
        None,
    )
    .unwrap();
    assert_eq!(por, "po");
    let mala = approve(7, "corto", false, None, &[], &[], None).unwrap_err();
    assert!(mala.contains("--sha debe ser"), "{mala}");
    let filas = vec![fila_sesion("po", HEAD_A, "opencode", "ses-1")];
    let doble = approve(
        7,
        HEAD_A,
        false,
        Some(&["po".to_string(), "tecnica".to_string()]),
        &["tecnica".to_string()],
        &filas,
        Some(("opencode", "ses-1")),
    )
    .unwrap_err();
    assert!(doble.contains("nunca dos firmas"), "{doble}");
}

#[test]
fn politica_y_ui() {
    assert_eq!(politica(false, None).unwrap(), vec!["tecnica".to_string()]);
    assert_eq!(politica(true, None).unwrap(), vec!["po".to_string()]);
    let r = |pr: u64, preview: Option<bool>, pide: bool| {
        let mut m = serde_json::Map::new();
        m.insert("pr".to_string(), json!(pr));
        m.insert("tiene_preview".to_string(), json!(preview.is_some()));
        m.insert("preview".to_string(), json!(preview.unwrap_or(false)));
        m.insert("pide_preview".to_string(), json!(pide));
        Value::Object(m)
    };
    // ui = false, no preview asked in the ticket: no UI.
    let recibos = vec![r(7, None, false)];
    assert_eq!(ui(7, "falso", &recibos), Some(false));
    // ui = false but the ticket asks `preview: si`: UI.
    let recibos = vec![r(7, None, true)];
    assert_eq!(ui(7, "falso", &recibos), Some(true));
    // Declared or missing `ui`: fail closed.
    let recibos = vec![r(7, None, false)];
    assert_eq!(ui(7, "otro", &recibos), Some(true));
    let invalida = politica(true, Some(&["inventado".to_string()])).unwrap_err();
    assert!(invalida.contains("roles de firma"), "{invalida}");
}

#[test]
fn candados_lee_y_sella_sobre_el_head() {
    let recibos = vec![json!({"pr": 7, "pr_head": HEAD_A,
        "candados_ok": "OK del dueño M-1", "candados_ok_head": HEAD_B})];
    assert_eq!(
        candados_en(7, None, Some(HEAD_B), &recibos, &|_| false).as_deref(),
        Some("OK del dueño M-1")
    );
    assert_eq!(candados_en(7, None, Some("c"), &recibos, &|_| false), None);
    assert_eq!(
        candados_en(7, Some("  OK  "), None, &[], &|_| false).as_deref(),
        Some("  OK  ")
    );
    let mut firma = Map::new();
    firma.insert("buzon".to_string(), json!("PO"));
    firma.insert("harness".to_string(), json!("opencode"));
    firma.insert("sesion".to_string(), json!("s"));
    let sello = candados_stamp("OK", Some(HEAD_A), Some(&firma)).expect("sello");
    assert_eq!(
        sello.get("candados_ok_head").and_then(Value::as_str),
        Some(HEAD_A)
    );
    assert_eq!(candados_stamp("  ", None, None), None);
}
