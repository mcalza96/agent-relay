//! RUST-61: `request.review` and `reviewer.*` (replaces the decision
//! asserts of `test_motor_revisar.py`, `test_merge_sin_segunda_revision.py`
//! and the verdict/group pins of `test_reviewer_una_vuelta.py`).

#![allow(clippy::unwrap_used)]

use relay_engine::revisar::{
    autorizar, frenos, grupo, leer_veredicto, op_group, op_review, op_review_brakes, op_verdict,
    validar, Recibo, Revision, GRUPO_HOY, GRUPO_REVISOR,
};
use serde_json::{json, Value};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_NUEVO: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn recibo(id: &str, commit: &str, revision: Option<Revision>) -> Recibo {
    Recibo {
        id: id.to_string(),
        commit: Some(commit.to_string()),
        revision,
    }
}

fn revision(veredicto: &str, commit: &str) -> Revision {
    Revision {
        veredicto: veredicto.to_string(),
        commit: Some(commit.to_string()),
        motivo: "faltó evidencia".to_string(),
    }
}

#[test]
fn sin_revision_no_bloquea_y_devuelve_vigente_si() {
    // Replacement: scripts/tests/test_merge_sin_segunda_revision.py::
    // MergeSinSegundaRevisionTest::test_sin_revision_no_espera_al_pm,
    // test_devuelve_vigente_bloquea_con_id_y_motivo,
    // test_devuelve_de_commit_anterior_no_bloquea_la_entrega_nueva.
    assert!(frenos(&[recibo("P-1", SHA, None)]).is_empty());
    let freno = frenos(&[recibo("P-1", SHA, Some(revision("devuelve", SHA)))]);
    assert_eq!(freno, vec!["el PM devolvió el pedido P-1: faltó evidencia"]);
    let vieja = recibo("P-1", SHA_NUEVO, Some(revision("devuelve", SHA)));
    assert!(frenos(&[vieja]).is_empty());
}

#[test]
fn revision_ok_vigente_deja_pasar() {
    // Replacement: scripts/tests/unit/cli/test_motor_revisar.py::
    // MotorRevisarTest::test_revision_ok_vigente_deja_pasar,
    // test_devuelve_de_entrega_anterior_no_bloquea_la_nueva.
    let ok = recibo("P-1", SHA, Some(revision("ok", SHA)));
    assert!(frenos(&[ok]).is_empty());
    let vieja = recibo("P-1", SHA_NUEVO, Some(revision("devuelve", SHA)));
    assert!(frenos(&[vieja]).is_empty());
}

#[test]
fn devuelve_exige_motivo_y_veredicto_conocido() {
    // Replacement: scripts/tests/unit/cli/test_motor_revisar.py::
    // MotorRevisarTest::test_devuelve_exige_motivo.
    assert!(validar("ok", "").is_ok());
    assert!(validar("devuelve", "porque sí").is_ok());
    let err = validar("devuelve", "  ").unwrap_err();
    assert!(err.contains("motivo"), "{err}");
    let err = validar("quizas", "").unwrap_err();
    assert!(err.contains("desconocido"), "{err}");
    assert!(err.contains("ok, devuelve"), "{err}");
}

#[test]
fn solo_el_pm_dueno_o_el_po_revisan() {
    // Replacement: scripts/tests/unit/cli/test_motor_revisar.py::
    // MotorRevisarTest::test_el_dev_no_se_revisa_a_si_mismo.
    assert!(autorizar("PM-x", Some("PM-x"), "PO", true, "P-1").is_ok());
    assert!(autorizar("PO", Some("PM-x"), "PO", true, "P-1").is_ok());
    let err = autorizar("", Some("PM-x"), "PO", false, "P-1").unwrap_err();
    assert!(err.contains("identidad"), "{err}");
    let err = autorizar("dev-1", Some("PM-x"), "PO", false, "P-1").unwrap_err();
    assert!(err.contains("no puede revisar"), "{err}");
    let err = autorizar("PM-otro", Some("PM-x"), "PO", true, "P-1").unwrap_err();
    assert!(err.contains("no es el PM dueño de P-1"), "{err}");
}

#[test]
fn op_review_valida_autoriza_y_devuelve_la_revision() {
    let base = || {
        json!({"id": "P-1", "veredicto": "ok", "motivo": "", "por": "PM-x",
               "dueno": "PM-x", "po_buzon": "PO", "es_pm": true,
               "tiene_recibo": true, "commit": SHA, "ticket": "T-1"})
    };
    let salida = op_review(&base()).unwrap();
    assert!(salida.get("error").is_none());
    assert_eq!(
        salida.get("revision").unwrap(),
        &json!({"veredicto": "ok", "commit": SHA, "por": "PM-x", "motivo": ""})
    );
    let mut dev = base();
    dev["veredicto"] = json!("devuelve");
    dev["motivo"] = json!("faltó evidencia");
    let salida = op_review(&dev).unwrap();
    assert_eq!(
        salida
            .get("revision")
            .unwrap()
            .get("motivo")
            .and_then(Value::as_str),
        Some("faltó evidencia")
    );
    assert_eq!(salida.get("ticket").and_then(Value::as_str), Some("T-1"));
    let mut sin_permiso = base();
    sin_permiso["por"] = json!("dev-1");
    sin_permiso["es_pm"] = json!(false);
    let salida = op_review(&sin_permiso).unwrap();
    assert!(salida
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("no puede revisar"));
    let mut sin_recibo = base();
    sin_recibo["tiene_recibo"] = json!(false);
    let salida = op_review(&sin_recibo).unwrap();
    assert!(salida
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("sin entrega registrada"));
}

#[test]
fn op_review_brakes_nombra_pedido_y_motivo() {
    let salida = op_review_brakes(&json!({"recibos": [
        {"id": "P-1", "commit": SHA,
         "revision": {"veredicto": "devuelve", "commit": SHA, "motivo": "m"}},
        {"id": "P-2", "commit": SHA, "revision": {"veredicto": "ok", "commit": SHA}},
    ]}))
    .unwrap();
    assert_eq!(
        salida.get("frenos").unwrap(),
        &json!(["el PM devolvió el pedido P-1: m"])
    );
}

#[test]
fn veredicto_fail_closed() {
    // Replacement: scripts/tests/unit/worktree/test_reviewer_una_vuelta.py::
    // VeredictoTest::test_ausente_invalido_y_sha_distinto_devuelven,
    // test_criterio_faltante_cuenta_como_devuelvo.
    let criterios = vec!["C1".to_string(), "C2".to_string()];
    let v = leer_veredicto(None, SHA, &criterios);
    assert_eq!(v.veredicto, "devuelvo");
    assert_eq!(v.motivo.as_deref(), Some("revisión incompleta"));
    assert_eq!(v.detalle.as_deref(), Some("veredicto ausente"));
    let v = leer_veredicto(Some("{no es json"), SHA, &criterios);
    assert_eq!(v.detalle.as_deref(), Some("JSON inválido"));
    let v = leer_veredicto(Some(r#"{"sha": "x"}"#), SHA, &criterios);
    assert_eq!(v.detalle.as_deref(), Some("sha distinto del head"));
    let parcial =
        format!(r#"{{"veredicto": "firmo", "sha": "{SHA}", "criterios": [{{"id": "C1"}}]}}"#);
    let v = leer_veredicto(Some(&parcial), SHA, &criterios);
    assert_eq!(v.veredicto, "devuelvo");
    assert_eq!(v.detalle.as_deref(), Some("criterio faltante: C2"));
    let malo = format!(r#"{{"veredicto": "quizas", "sha": "{SHA}", "criterios": []}}"#);
    let v = leer_veredicto(Some(&malo), SHA, &[]);
    assert_eq!(v.detalle.as_deref(), Some("veredicto inválido"));
}

#[test]
fn firmo_completo_no_tiene_motivo() {
    // Replacement: scripts/tests/unit/worktree/test_reviewer_una_vuelta.py::
    // VeredictoTest::test_completo_y_firmo_con_aviso_al_que_decide (verdict half).
    let completo = format!(
        r#"{{"veredicto": "firmo", "sha": "{SHA}",
            "criterios": [{{"id": "C1"}}, {{"id": "C2"}}]}}"#
    );
    let v = leer_veredicto(Some(&completo), SHA, &["C1".to_string(), "C2".to_string()]);
    assert_eq!(v.veredicto, "firmo");
    assert_eq!(v.motivo, None);
    assert_eq!(v.detalle, None);
    let salida = op_verdict(&json!({"contenido": null, "sha": SHA, "criterios": ["C1"]})).unwrap();
    assert_eq!(
        salida.get("veredicto").and_then(Value::as_str),
        Some("devuelvo")
    );
}

#[test]
fn grupo_estable_y_bordes() {
    // Replacement: scripts/tests/unit/worktree/test_reviewer_una_vuelta.py::
    // GrupoTest (hash half; config reads stay caller-side).
    for pedido in ["A", "B", "C", "PEDIDO-LARGO"] {
        assert_eq!(grupo(pedido, true, 0.0), GRUPO_HOY);
        assert_eq!(grupo(pedido, true, 1.0), GRUPO_REVISOR);
        assert_eq!(grupo(pedido, false, 1.0), GRUPO_HOY);
    }
    let pedidos: Vec<String> = (0..60).map(|i| format!("PEDIDO-{i}")).collect();
    let grupos: Vec<&str> = pedidos.iter().map(|p| grupo(p, true, 0.5)).collect();
    assert_eq!(
        grupos,
        pedidos
            .iter()
            .map(|p| grupo(p, true, 0.5))
            .collect::<Vec<_>>()
    );
    assert!(grupos.contains(&GRUPO_REVISOR));
    assert!(grupos.contains(&GRUPO_HOY));
    let salida = op_group(&json!({"pedido": "A", "activo": true, "fraccion": 1.0})).unwrap();
    assert_eq!(
        salida.get("grupo").and_then(Value::as_str),
        Some(GRUPO_REVISOR)
    );
}

#[test]
fn revision_parity_con_python() {
    // Criterion 2: the binary reproduces the Python `revisar` output on a
    // fixture (captured from `worktree.review.revisar` before the bridge:
    // revision {"veredicto","commit","por","motivo"} verbatim, `fecha` added
    // caller-side, `devuelve` prints the `status.py marcar` line).
    let base = || {
        json!({"id": "P-1", "veredicto": "ok", "motivo": "", "por": "PM-x",
               "dueno": "PM-x", "po_buzon": "PO", "es_pm": true,
               "tiene_recibo": true,
               "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
               "ticket": "T-1"})
    };
    let ok = serde_json::to_string(&op_review(&base()).unwrap()).unwrap();
    insta::assert_snapshot!(ok, @r###"{"revision":{"commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","motivo":"","por":"PM-x","veredicto":"ok"}}"###);
    let mut dev = base();
    dev["veredicto"] = json!("devuelve");
    dev["motivo"] = json!("faltó evidencia");
    let dev = serde_json::to_string(&op_review(&dev).unwrap()).unwrap();
    insta::assert_snapshot!(dev, @r###"{"revision":{"commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","motivo":"faltó evidencia","por":"PM-x","veredicto":"devuelve"},"ticket":"T-1"}"###);
}
