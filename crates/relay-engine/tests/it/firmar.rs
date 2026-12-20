//! RUST-61: `request.sign` and friends (replaces the decision asserts of
//! `test_aprobaciones.py`, `test_firma_roles_unidos.py`,
//! `test_flujo_pr_canonico.py`, `test_firma_delta.py` and
//! `test_cola_reubica_arbol.py`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_base::firma_ops::{approve, candados, candados_stamp, ui};
use relay_engine_base::firmar::{cabeza_ok, doble_firma, politica, rol_firmante, Exigir};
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

fn exigir_base<'a>(
    sha: &'a str,
    requeridas: &'a [String],
    filas: &'a [Map<String, Value>],
    misma: &'a dyn Fn(&str) -> bool,
) -> Exigir<'a> {
    Exigir {
        pr: 7,
        sha,
        root: "inbox",
        registrado: Some(sha),
        frenos: &[],
        requeridas,
        filas,
        misma,
        buzon_de: &|_| String::new(),
        roles_de: &|_| Vec::new(),
        sesion_de: &|_| None,
    }
}

fn mapas_claude() -> (
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeMap<String, Vec<String>>,
) {
    use std::collections::BTreeMap;
    let mut buzon = BTreeMap::new();
    buzon.insert("po".to_string(), "claude".to_string());
    buzon.insert("tecnica".to_string(), "claude".to_string());
    let mut roles = BTreeMap::new();
    roles.insert(
        "claude".to_string(),
        vec!["po".to_string(), "tecnica".to_string()],
    );
    (buzon, roles)
}

#[test]
fn exige_todas_las_firmas_sobre_el_head_exacto() {
    // Replacement: scripts/tests/unit/worktree/test_aprobaciones.py::
    // AprobacionesTest::test_exige_todas_las_firmas_sobre_el_head_exacto.
    let filas = vec![fila("po", HEAD_A)];
    let buzon = |rol: &str| {
        if rol == "po" {
            "PO".to_string()
        } else {
            "claude".to_string()
        }
    };
    let roles = |buzon: &str| {
        if buzon == "PO" {
            vec!["po".to_string()]
        } else {
            vec!["tecnica".to_string()]
        }
    };
    let e = Exigir {
        pr: 7,
        sha: HEAD_A,
        root: "inbox",
        registrado: Some(HEAD_A),
        frenos: &[],
        requeridas: &["po".to_string(), "tecnica".to_string()],
        filas: &filas,
        misma: &|_| false,
        buzon_de: &buzon,
        roles_de: &roles,
        sesion_de: &|_| None,
    };
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("faltan aprobaciones tecnica"), "{err}");
    let filas = vec![fila("po", HEAD_A), fila("tecnica", HEAD_A)];
    let e2 = Exigir { filas: &filas, ..e };
    let usadas = relay_engine_base::firmar::exigir(&e2).unwrap();
    assert_eq!(usadas.len(), 2);
    for u in &usadas {
        assert!(u.fila.get("heredada").is_none());
    }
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
fn herencia_del_mismo_arbol_autoriza_sin_filas_nuevas() {
    // Replacement: scripts/tests/integration/worktree/test_firma_delta.py::
    // FirmaDeltaPuro (herencia, seguridad, rol, mensaje, sin escritura, exacta).
    let (buzon_mapa, roles_mapa) = mapas_claude();
    let filas = vec![fila("po", HEAD_A), fila("tecnica", HEAD_A)];
    let misma = |origen: &str| origen == HEAD_A;
    let e = Exigir {
        pr: 7,
        sha: HEAD_B,
        root: "inbox",
        registrado: Some(HEAD_B),
        frenos: &[],
        requeridas: &["po".to_string(), "tecnica".to_string()],
        filas: &filas,
        misma: &misma,
        buzon_de: &|rol| buzon_mapa.get(rol).cloned().unwrap_or_default(),
        roles_de: &|buzon| roles_mapa.get(buzon).cloned().unwrap_or_default(),
        sesion_de: &|_| None,
    };
    let usadas = relay_engine_base::firmar::exigir(&e).unwrap();
    assert_eq!(usadas.len(), 2);
    for u in &usadas {
        assert_eq!(u.fila.get("sha").and_then(Value::as_str), Some(HEAD_A));
        let nota = u.fila.get("heredada").and_then(Value::as_str).unwrap_or("");
        assert!(nota.contains(&HEAD_A[..12]), "{nota}");
        assert!(nota.contains("mismo árbol fusionado"), "{nota}");
    }
}

#[test]
fn arbol_distinto_y_rol_ajeno_no_heredan() {
    // Replacement: scripts/tests/integration/worktree/test_firma_delta.py::
    // FirmaDeltaPuro::test_seguridad_delta_distinto_no_hereda,
    // test_rol_tecnica_heredada_no_cubre_po,
    // test_mensaje_de_exigir_dice_sha_de_origen.
    let filas = vec![fila("tecnica", HEAD_A)];
    let requeridas = vec!["po".to_string(), "tecnica".to_string()];
    let e = exigir_base(HEAD_B, &requeridas, &filas, &|_| true);
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("faltan aprobaciones po"), "{err}");
    assert!(!err.contains("tecnica"), "{err}");
    let filas = vec![fila("po", HEAD_A)];
    let e = exigir_base(HEAD_B, &requeridas, &filas, &|_| true);
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("faltan aprobaciones tecnica"), "{err}");
    assert!(err.contains(&HEAD_A[..12]), "{err}");
}

#[test]
fn arbol_distinto_no_hereda_aunque_haya_firmas() {
    // Replacement: scripts/tests/integration/worktree/test_firma_delta.py::
    // FirmaDeltaPuro::test_seguridad_delta_distinto_no_hereda;
    // scripts/tests/test_cola_reubica_arbol.py::
    // ColaReubicaArbolE2e::test_criterio3_rechaza_indentacion_que_patch_id_dejaba_pasar,
    // test_criterio4_conflicto_resuelto_no_hereda.
    // Decision half: with a different merged tree (`misma` false) no row is
    // inherited, even with united roles and signatures on the old head. The
    // tree-level sensitivity (indentation, resolved conflicts) lives in
    // `relay-git` (`misma_fusion_*`); the e2e wiring stays in the restored
    // Python e2e.
    let (buzon_mapa, roles_mapa) = mapas_claude();
    let filas = vec![fila("po", HEAD_A), fila("tecnica", HEAD_A)];
    let requeridas = vec!["po".to_string(), "tecnica".to_string()];
    let e = Exigir {
        pr: 7,
        sha: HEAD_B,
        root: "inbox",
        registrado: Some(HEAD_B),
        frenos: &[],
        requeridas: &requeridas,
        filas: &filas,
        misma: &|_| false,
        buzon_de: &|rol| buzon_mapa.get(rol).cloned().unwrap_or_default(),
        roles_de: &|buzon| roles_mapa.get(buzon).cloned().unwrap_or_default(),
        sesion_de: &|_| None,
    };
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("faltan aprobaciones po"), "{err}");
    assert!(err.contains("tecnica"), "{err}");
}

/// REVISION-UNICA-PO: the PO's signature on the head is the whole review;
/// nothing else is demanded once it is there.
#[test]
fn the_pos_signature_alone_satisfies_the_decision() {
    let requeridas = vec!["tecnica".to_string()];
    let e = exigir_base(HEAD_A, &requeridas, &[], &|_| false);
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("faltan aprobaciones tecnica"), "{err}");
    let filas = vec![fila("tecnica", HEAD_A)];
    let usadas =
        relay_engine_base::firmar::exigir(&exigir_base(HEAD_A, &requeridas, &filas, &|_| false))
            .unwrap();
    assert_eq!(usadas.len(), 1);
}

/// REVISION-UNICA-PO (d): a live PM `devuelve` is a veto: it refuses even
/// with the signature there.
#[test]
fn a_live_return_vetoes_even_a_signed_head() {
    let requeridas = vec!["tecnica".to_string()];
    let filas = vec![fila("tecnica", HEAD_A)];
    let frenos = vec!["T-1 devuelto por PM-x: falta evidencia".to_string()];
    let e = Exigir {
        frenos: &frenos,
        ..exigir_base(HEAD_A, &requeridas, &filas, &|_| false)
    };
    let err = relay_engine_base::firmar::exigir(&e).unwrap_err();
    assert!(err.contains("devuelto por PM-x"), "{err}");
}

/// The owner's `/merge` is a signature like any other: the row `aprobar`
/// writes naming the comment satisfies the policy on its own.
#[test]
fn the_owners_merge_signature_satisfies_the_policy() {
    let url = "https://github.com/o/r/pull/7#issuecomment-1";
    let mut firma = fila("po", HEAD_A);
    firma.insert(
        "nota".to_string(),
        json!(format!("comentario /merge del dueño: {url}")),
    );
    let filas = vec![firma];
    let requeridas = vec!["po".to_string()];
    let e = exigir_base(HEAD_A, &requeridas, &filas, &|_| false);
    assert!(relay_engine_base::firmar::exigir(&e).is_ok());
    let e = exigir_base(HEAD_A, &requeridas, &[], &|_| false);
    assert!(relay_engine_base::firmar::exigir(&e).is_err());
}

#[test]
fn firma_unida_cubre_el_rol_pendiente() {
    // Replacement: scripts/tests/unit/worktree/test_firma_roles_unidos.py::
    // FirmaRolesUnidosTest::test_rojo_sin_fix_firma_po_antigua_cubre_tecnica_sin_ui.
    let (buzon_mapa, roles_mapa) = mapas_claude();
    let filas = vec![fila("po", HEAD_A)];
    let e = Exigir {
        pr: 7,
        sha: HEAD_A,
        root: "inbox",
        registrado: Some(HEAD_A),
        frenos: &[],
        requeridas: &["po".to_string(), "tecnica".to_string()],
        filas: &filas,
        misma: &|_| false,
        buzon_de: &|rol| buzon_mapa.get(rol).cloned().unwrap_or_default(),
        roles_de: &|buzon| roles_mapa.get(buzon).cloned().unwrap_or_default(),
        sesion_de: &|_| None,
    };
    let usadas = relay_engine_base::firmar::exigir(&e).unwrap();
    assert_eq!(usadas.len(), 2);
    assert_eq!(
        usadas[1].fila.get("por").and_then(Value::as_str),
        Some("po")
    );
    assert!(usadas[1]
        .fila
        .get("cubre")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("cubre tecnica"));
}

#[test]
fn misma_sesion_del_rol_cubre_sin_segunda_firma() {
    // Replacement: PO-TECNICO half of
    // scripts/tests/unit/worktree/test_po_tecnico.py (kept file pins the
    // wiring; the decision lives here).
    let filas = vec![fila_sesion("po", HEAD_A, "opencode", "ses-9")];
    let e = Exigir {
        pr: 7,
        sha: HEAD_A,
        root: "inbox",
        registrado: Some(HEAD_A),
        frenos: &[],
        requeridas: &["po".to_string(), "tecnica".to_string()],
        filas: &filas,
        misma: &|_| false,
        buzon_de: &|rol| rol.to_string(),
        roles_de: &|_| Vec::new(),
        sesion_de: &|buzon| {
            if buzon == "tecnica" {
                Some(("opencode".to_string(), "ses-9".to_string()))
            } else {
                None
            }
        },
    };
    let usadas = relay_engine_base::firmar::exigir(&e).unwrap();
    assert_eq!(usadas.len(), 2);
    assert!(usadas[1]
        .fila
        .get("cubre")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("misma sesión del rol"));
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
        candados(7, None, Some(HEAD_B), &recibos).as_deref(),
        Some("OK del dueño M-1")
    );
    assert_eq!(candados(7, None, Some("c"), &recibos), None);
    assert_eq!(
        candados(7, Some("  OK  "), None, &[]).as_deref(),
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
