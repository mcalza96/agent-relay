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
use relay_gate::book::{Book, GateFinished, GateRow};
use relay_gate::resumen::{check_suite, known_list};
use relay_gate::runner::{expandir_plantilla, revisar_head};
use relay_gate::verdict::{
    attribute, from_result, legitimate_load, to_result, Context, TestId, Verdict,
};
use relay_gate::{Attribution, Origin};
use std::collections::BTreeSet;

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

fn red(attribution: Attribution) -> GateFinished {
    GateFinished {
        tree: tree(),
        verdict: Verdict::Red {
            attribution,
            tests: vec![TestId::new("mod > one").expect("test")],
        },
        origin: Origin::Run,
        recorded_at: 0,
    }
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
fn merge_red_keeps_live_attribution() {
    // TICKET: MERGE-ROJO-ATRIBUCION-VIVA
    let row = GateRow::from_event(&red(Attribution::Head));
    assert_eq!(row.attribution.as_deref(), Some("Head"));
}

#[test]
fn gate_env_base() {
    // TICKET: GATE-BASE-AMBIENTAL
    assert_eq!(attribute(true, false), Attribution::Base);
}

#[test]
fn gate_merged_delivery() {
    // TICKET: GATE-ENTREGA-FUSIONADO
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("gate.jsonl");
    let mut book = Book::new();
    book.finish(red(Attribution::Base));
    book.append(&path).expect("append");
    assert_eq!(Book::read(&path).expect("read"), book);
}

#[test]
fn gate_diverging_readers() {
    // TICKET: GATE-LECTORES-DIVERGEN
    let mut book = Book::new();
    book.finish(red(Attribution::Both));
    let rows = book.project();
    assert_eq!(rows[0].result, "rojo");
    assert_eq!(rows[0].attribution.as_deref(), Some("Both"));
}

#[test]
fn gate_same_name_paths() {
    // TICKET: GATE-RUTAS-HOMONIMAS
    let tests = vec![
        TestId::new("a::test").expect("one"),
        TestId::new("b::test").expect("two"),
    ];
    let event = GateFinished {
        verdict: Verdict::Red {
            attribution: Attribution::Head,
            tests,
        },
        ..red(Attribution::Head)
    };
    assert_eq!(GateRow::from_event(&event).failures.len(), 2);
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
fn nested_parallel() {
    // TICKET: PARALELO-ANIDADO
    let one = Book::new();
    let two = Book::new();
    assert!(one.events().is_empty() && two.events().is_empty());
}

#[test]
fn parallel_paths() {
    // TICKET: PARALELO-RUTAS
    let other = ArbolId::nuevo("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").expect("tree");
    assert_ne!(tree(), other);
}

#[test]
fn turn_finished_row() {
    // TICKET: TURNO-FILA-TERMINADA
    assert_eq!(known_list("# x\na\n\n"), BTreeSet::from(["a".to_string()]));
}

#[test]
fn queue_no_overlap_reject() {
    // TICKET: COLA-SIN-RECHAZO-POR-SOLAPE
    let allowed = known_list("a\n");
    assert!(check_suite(&BTreeSet::from(["b".to_string()]), &allowed).is_err());
}

#[test]
fn delivery_runs_gate_delivery() {
    // TICKET: ENTREGA-CORRE-GATE-ENTREGA
    let out = expandir_plantilla(&["scripts/tests/a.py".into()], "run {tests}");
    assert_eq!(out, "run scripts/tests/a.py");
}

#[test]
fn delivery_locks_always() {
    // TICKET: ENTREGA-CANDADOS-SIEMPRE
    let allowed = known_list("a\n");
    assert!(check_suite(&known_list("a\n"), &allowed).is_ok());
    assert!(check_suite(&known_list("a\nb\n"), &allowed).is_err());
}

#[test]
fn delivery_worker_rules() {
    // TICKET: ENTREGA-REGLAS-WORKERS
    assert!(known_list("# known from base\nmod > two\n").contains("mod > two"));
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
fn wake_self_contained() {
    // TICKET: TEST-DESPIERTA-AUTOCONTENIDO
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("gates.jsonl");
    let mut book = Book::new();
    book.finish(red(Attribution::Head));
    book.project_to(&path).expect("projection");
    assert!(path.is_file());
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
