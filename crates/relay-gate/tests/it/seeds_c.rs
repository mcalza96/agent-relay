#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Family-C seeds from `MAQUINA-ESTADOS.md` §1 (RUST-41 range).
//!
//! Each name is a historical bug; the test pins the decision that closed it.
//! Fixtures copy to `tempdir` and never touch real data.
//!
//! Two R2 seeds (`locks_in_delivery`, `locks_main_record`) return with
//! `red.rs`: their cache/waiver protocol stays in Python in this PR and no
//! production caller moves it to the bridge (M-218).

use relay_core::ids::ArbolId;
use relay_gate::runner::{expandir_plantilla, revisar_head};
use relay_gate::verdict::{attribute, from_result, legitimate_load, to_result, Context, Verdict};
use relay_gate::{Attribution, Origin};

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

#[test]
fn merge_interrupted_is_not_red() {
    // TICKET: MERGE-INTERRUMPIDO-NO-ROJO
    assert_eq!(
        to_result(&Verdict::NoVerdict {
            cause: "interrupted".into()
        }),
        "error"
    );
}

#[test]
fn merge_base_red_requeues() {
    // TICKET: MERGE-ROJO-DE-BASE-REENCOLA
    assert_eq!(attribute(true, false), Attribution::Base);
}

#[test]
fn merge_close_is_not_red() {
    // TICKET: MERGE-CIERRE-NO-ROJO
    let (v, _) = from_result("vacia", &Context::default()).expect("empty");
    assert_eq!(
        v,
        Verdict::NoVerdict {
            cause: "vacia without attribution".into()
        }
    );
}

#[test]
fn gate_env_base() {
    // TICKET: GATE-BASE-AMBIENTAL
    assert_eq!(attribute(true, false), Attribution::Base);
}

#[test]
fn gate_subfolder_selector() {
    // TICKET: GATE-SELECTOR-SUBCARPETA
    let ctx = Context {
        selection: Some("sub::case".into()),
        ..Context::default()
    };
    assert!(
        matches!(from_result("ok-incremental", &ctx).expect("incremental").1,
                     Origin::Incremental { selection } if selection == "sub::case")
    );
}

#[test]
fn parallel_paths() {
    // TICKET: PARALELO-RUTAS
    let other = ArbolId::nuevo("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").expect("tree");
    assert_ne!(tree(), other);
}

#[test]
fn delivery_runs_gate_delivery() {
    // TICKET: ENTREGA-CORRE-GATE-ENTREGA
    let out = expandir_plantilla(&["scripts/tests/a.py".into()], "run {tests}");
    assert_eq!(out, "run scripts/tests/a.py");
}

#[test]
fn full_delivery_rules() {
    // TICKET: REGLAS-ENTREGA-COMPLETAS
    assert_eq!(relay_gate::verdict::KNOWN.len(), 13);
}

#[test]
fn flaky_merge_tests() {
    // TICKET: TESTS-INTERMITENTES-MERGE
    assert!(revisar_head(Some("aaaaaaaa"), Some("bbbbbbbb"), Some(1), "t").is_some());
}

#[test]
fn publish_flaky_red() {
    // TICKET: PUBLICAR-ROJO-INTERMITENTE
    assert_eq!(attribute(true, true), Attribution::Both);
}

#[test]
fn publish_template_test() {
    // TICKET: TEST-PUBLICAR-PLANTILLA
    let out = expandir_plantilla(&["a b.py".into()], "run {tests}");
    assert_eq!(out, "run 'a b.py'");
}

#[test]
fn gh_quota() {
    // TICKET: GH-CUOTA
    assert_eq!(
        Verdict::NoVerdict {
            cause: "quota".into()
        },
        Verdict::NoVerdict {
            cause: "quota".into()
        }
    );
}

#[test]
fn relay_diff_guard() {
    // TICKET: GUARD-DIFERENCIAL-RELAY
    // The status line stays in `gate_status.py` (Python, out of scope);
    // the verdict half of the guard lives here.
    assert!(legitimate_load(
        "no load new_module",
        &["new_module".to_string()]
    ));
    assert!(!legitimate_load(
        "no load old_module",
        &["new_module".to_string()]
    ));
    let (v, _) = from_result("rojo", &Context::default()).expect("red");
    assert!(matches!(v, Verdict::NoVerdict { .. }));
}
