//! RUST-61: `request.review` (replaces the decision asserts of
//! `test_motor_revisar.py` and `test_merge_sin_segunda_revision.py`).

#![allow(clippy::unwrap_used)]

use relay_engine_base::revisar::{autorizar, frenos, frenos_sobre, review, validar};
use relay_request::revisar::{Recibo, Revision};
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
    assert_eq!(
        freno,
        vec!["el supervisor devolvió el pedido P-1: faltó evidencia"]
    );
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
fn devuelve_exige_motivo_causa_cerrada_y_veredicto_conocido() {
    // Replacement: scripts/tests/unit/cli/test_motor_revisar.py::
    // MotorRevisarTest::test_devuelve_exige_motivo.
    assert!(validar("ok", "", "").is_ok());
    assert!(validar("ok", "", "lo que sea").is_ok());
    assert!(validar("devuelve", "porque sí", "rojo-dev").is_ok());
    assert!(validar("devuelve", "porque sí", "revision-calidad").is_ok());
    let err = validar("devuelve", "  ", "rojo-dev").unwrap_err();
    assert!(err.contains("motivo"), "{err}");
    for causa in ["", "  ", "ya no", "Revision-calidad", "otro"] {
        let err = validar("devuelve", "porque sí", causa).unwrap_err();
        assert!(err.contains("--causa"), "{causa}: {err}");
        assert!(err.contains("revision-calidad"), "{causa}: {err}");
    }
    let err = validar("quizas", "", "").unwrap_err();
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
    assert!(err.contains("no es el dueño de P-1"), "{err}");
}

#[test]
fn review_valida_autoriza_y_devuelve_la_revision() {
    let salida = review(
        "P-1",
        "ok",
        "",
        "",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        true,
        Some(SHA),
        Some("T-1"),
    )
    .unwrap();
    assert_eq!(
        salida.revision,
        json!({"veredicto": "ok", "commit": SHA, "por": "PM-x", "motivo": ""})
    );
    let salida = review(
        "P-1",
        "devuelve",
        "faltó evidencia",
        "revision-calidad",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        true,
        Some(SHA),
        Some("T-1"),
    )
    .unwrap();
    assert_eq!(
        salida.revision.get("motivo").and_then(Value::as_str),
        Some("faltó evidencia")
    );
    assert_eq!(
        salida.revision.get("causa").and_then(Value::as_str),
        Some("revision-calidad")
    );
    assert_eq!(salida.ticket.as_deref(), Some("T-1"));
    let sin_causa = review(
        "P-1",
        "devuelve",
        "faltó evidencia",
        "",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        true,
        Some(SHA),
        Some("T-1"),
    )
    .unwrap_err();
    assert!(sin_causa.contains("--causa"), "{sin_causa}");
    let sin_permiso = review(
        "P-1",
        "ok",
        "",
        "",
        "dev-1",
        Some("PM-x"),
        "PO",
        false,
        true,
        Some(SHA),
        Some("T-1"),
    )
    .unwrap_err();
    assert!(sin_permiso.contains("no puede revisar"), "{sin_permiso}");
    let sin_recibo = review(
        "P-1",
        "ok",
        "",
        "",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        false,
        Some(SHA),
        Some("T-1"),
    )
    .unwrap_err();
    assert!(
        sin_recibo.contains("sin entrega registrada"),
        "{sin_recibo}"
    );
}

#[test]
fn frenos_sobre_nombra_pedido_y_motivo() {
    let salida = frenos_sobre(&[
        json!({"id": "P-1", "commit": SHA,
         "revision": {"veredicto": "devuelve", "commit": SHA, "motivo": "m"}}),
        json!({"id": "P-2", "commit": SHA, "revision": {"veredicto": "ok", "commit": SHA}}),
    ]);
    assert_eq!(
        salida,
        vec!["el supervisor devolvió el pedido P-1: m".to_string()]
    );
}

#[test]
fn revision_parity_con_python() {
    // Criterion 2: the typed review reproduces the Python `revisar` output
    // (revision {"veredicto","commit","por","motivo"} verbatim, `fecha`
    // added caller-side; `devuelve` carries no `relay status marcar`
    // recipe: the `Devuelto` event plus the revision derive `returned`).
    let ok = review(
        "P-1",
        "ok",
        "",
        "",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        true,
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some("T-1"),
    )
    .unwrap();
    let ok = serde_json::to_string(&ok.revision).unwrap();
    insta::assert_snapshot!(ok, @r###"{"commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","motivo":"","por":"PM-x","veredicto":"ok"}"###);
    let dev = review(
        "P-1",
        "devuelve",
        "faltó evidencia",
        "revision-calidad",
        "PM-x",
        Some("PM-x"),
        "PO",
        true,
        true,
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some("T-1"),
    )
    .unwrap();
    assert_eq!(dev.ticket.as_deref(), Some("T-1"));
    let dev = serde_json::to_string(&dev.revision).unwrap();
    insta::assert_snapshot!(dev, @r###"{"causa":"revision-calidad","commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","motivo":"faltó evidencia","por":"PM-x","veredicto":"devuelve"}"###);
}
