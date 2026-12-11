#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Verdict properties: total mapping, no guessed attribution, projection.
//!
//! No case per historical row: the 13 values live once in `verdict::KNOWN`
//! and every property iterates generically. Family-C bugs stay as seeds in
//! `seeds_c.rs`.

use relay_core::ids::ArbolId;
use relay_gate::book::{Book, GateFinished, GateRow};
use relay_gate::cola_estado;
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

#[test]
fn without_a_verdict_row_nothing_changes_and_no_green_is_invented() {
    // Criterio 3: el interrumpido con sin-resultados y sin fila de veredicto
    // (ni libro ni fila de infra del mismo tree) sigue pidiendo reintento.
    use serde_json::json;
    let sha = "2ea428e9bb5d33ccd2db9b4d86f1745cc6b52fc0";
    let fila: relay_gate::cola::Entrada = serde_json::from_value(json!({"id": "G-3006",
        "seq": 3006, "tipo": "entrega", "estado": "interrumpido", "sha": sha,
        "encolado": "2026-12-08T19:30:34-03:00",
        "detalle": "sin-resultados: gate incremental sin resultados"}))
    .unwrap();
    let infra = vec![
        json!({"sha": sha, "sha_dev": sha, "inicio": "2026-12-08T22:41:56+00:00",
        "resultado": "rojo", "modo": "incremental",
        "motivo": "sin-resultados", "tests": null, "fallos": null}),
    ];
    let mut filas = vec![fila];
    assert!(cola_estado::cosechar(&mut filas, &infra).is_empty());
    assert_eq!(filas[0].estado, "interrumpido");
    assert!(filas[0].resto["detalle"]
        .as_str()
        .unwrap()
        .contains("sin-resultados"));
    let vacio: Vec<serde_json::Value> = Vec::new();
    assert!(cola_estado::cosechar(&mut filas, &vacio).is_empty());
    assert_eq!(filas[0].estado, "interrumpido");
}
