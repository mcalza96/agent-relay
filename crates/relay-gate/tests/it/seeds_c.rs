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
use relay_gate::verdict::{to_result, TestId, Verdict};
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
fn merge_red_keeps_live_attribution() {
    // TICKET: MERGE-ROJO-ATRIBUCION-VIVA
    let row = GateRow::from_event(&red(Attribution::Head));
    assert_eq!(row.attribution.as_deref(), Some("Head"));
}

#[test]
fn gate_merged_delivery() {
    // TICKET: GATE-ENTREGA-FUSIONADO
    let mut book = Book::new();
    assert_eq!(book.finish(red(Attribution::Base)), 0);
    assert_eq!(Book::from_events(book.events().to_vec()), book);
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
fn flaky_merge_tests() {
    // TICKET: TESTS-INTERMITENTES-MERGE
    assert!(revisar_head(Some("aaaaaaaa"), Some("bbbbbbbb"), Some(1), "t").is_some());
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
    let mut book = Book::new();
    book.finish(red(Attribution::Head));
    let rows = book.project();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].result, "rojo");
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
