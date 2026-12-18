#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Verdict properties: no guessed attribution, projection.
//!
//! No case per historical row: the properties iterate generically. Family-C
//! bugs stay as seeds in `seeds_c.rs`.

use relay_core::ids::ArbolId;
use relay_gate::book::{Book, GateFinished, GateRow};
use relay_gate::cola_estado;
use relay_gate::verdict::{TestId, Verdict};
use relay_gate::{Attribution, Origin};

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

#[test]
fn red_without_attribution_degrades_and_never_persists_it() {
    let verdict = Verdict::NoVerdict {
        cause: "rojo without attribution".to_string(),
    };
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
    let mut book = Book::new();
    book.finish(GateFinished {
        tree: tree(),
        verdict: Verdict::Red {
            attribution: Attribution::Head,
            tests: vec![TestId::new("mod > one").expect("id")],
        },
        origin: Origin::Run,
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
