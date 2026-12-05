#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Verdict properties: total mapping, no guessed attribution, projection.
//!
//! No case per historical row: the 13 values live once in `verdict::KNOWN`
//! and every property iterates generically. Family-C bugs stay as seeds in
//! `seeds_c.rs`.

use relay_core::ids::ArbolId;
use relay_gate::book::{Book, GateFinished, GateRow};
use relay_gate::verdict::{
    from_result, is_known_value, to_result, Context, TestId, Verdict, KNOWN,
};
use relay_gate::{Attribution, Origin};

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

fn ctx_with_attribution() -> Context {
    Context {
        tree: Some(tree()),
        attribution: Some(Attribution::Head),
        tests: vec![TestId::new("mod > one").expect("id")],
        ..Context::default()
    }
}

#[test]
fn catalog_has_thirteen_known_values() {
    assert_eq!(KNOWN.len(), 13);
    for value in KNOWN {
        assert!(is_known_value(value), "{value} must be known");
    }
    assert!(!is_known_value("brand-new-value"));
    assert!(from_result("brand-new-value", &Context::default()).is_err());
}

#[test]
fn every_known_value_maps_without_guessing() {
    for value in KNOWN {
        // Give the mapper what it needs so the property is about totality,
        // not about missing context: tree for cache, attribution for reds.
        let ctx = Context {
            tree: Some(tree()),
            attribution: Some(Attribution::Base),
            tests: vec![TestId::new("mod > one").expect("id")],
            selection: Some("sel::case".to_string()),
            ..Context::default()
        };
        let (verdict, origin) = from_result(value, &ctx).expect("total mapping");
        // Origin never leaks into the verdict text and vice versa.
        match origin {
            Origin::Run => assert!(matches!(
                verdict,
                Verdict::Green | Verdict::Red { .. } | Verdict::NoVerdict { .. }
            )),
            Origin::Cache { .. } | Origin::Incremental { .. } => {
                assert_eq!(verdict, Verdict::Green)
            }
        }
        // Inverse projection stays inside the old vocabulary.
        assert!(is_known_value(to_result(&verdict)) || to_result(&verdict) == "verde");
    }
}

#[test]
fn red_without_attribution_degrades_and_never_persists_it() {
    let (verdict, origin) = from_result("rojo", &Context::default()).expect("maps");
    assert!(matches!(verdict, Verdict::NoVerdict { .. }));
    assert_eq!(origin, Origin::Run);
    let row = GateRow::from_event(&GateFinished {
        tree: tree(),
        verdict,
        origin: Origin::Run,
        recorded_at: 0,
    });
    assert_eq!(row.attribution, None);
    assert_eq!(row.result, "error");
}

#[test]
fn red_with_attribution_round_trips_through_the_book() {
    let ctx = ctx_with_attribution();
    let (verdict, origin) = from_result("rojo", &ctx).expect("red");
    assert!(matches!(verdict, Verdict::Red { .. }));
    let mut book = Book::new();
    book.finish(GateFinished {
        tree: tree(),
        verdict,
        origin,
        recorded_at: 0,
    });
    let rows = book.project();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].attribution.as_deref(), Some("Head"));
    assert_eq!(rows[0].failures, vec!["mod > one".to_string()]);
}
