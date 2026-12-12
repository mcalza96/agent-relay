//! A ticket with no live request and no integrated delivery reads as
//! «sin intento»: only discarded receipts (or none) derive `pending`, while a
//! live launch still grafts the row to `in progress`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_board::reunir::{derivar_ticket, Recibo, Tablero};
use std::collections::{BTreeMap, BTreeSet};

fn tablero(recibos: Vec<(&str, &str, &str)>, lanzamientos: Vec<(&str, &str)>) -> Tablero {
    let mut rs = BTreeMap::new();
    for (id, ticket, status) in recibos {
        rs.insert(
            id.to_string(),
            Recibo {
                id: id.to_string(),
                ticket: ticket.to_string(),
                datos: serde_json::json!({"id": id, "ticket": ticket, "status": status}),
                en_main: false,
            },
        );
    }
    let mut vivos = BTreeSet::new();
    let mut ls = Vec::new();
    for (id, ticket) in lanzamientos {
        vivos.insert(id.to_string());
        ls.push(serde_json::json!({"id": id, "ticket": ticket, "ts": "2026-12-01"}));
    }
    Tablero {
        filas: Vec::new(),
        decisiones: BTreeMap::new(),
        recibos: rs,
        lanzamientos: ls,
        vivos,
        trailers: BTreeSet::new(),
    }
}

/// Only discarded receipts, no live launch: «sin intento», `pending`.
#[test]
fn ticket_with_only_discarded_receipts_derives_pending() {
    let t = tablero(
        vec![
            ("Q-1", "T-1", "descartado"),
            ("Q-2", "T-1", "discarded"),
            ("Q-3", "T-1", "superseded"),
        ],
        vec![],
    );
    assert_eq!(
        derivar_ticket(&t, "T-1", "pending", &|_| 1),
        (
            "pending".to_string(),
            "sin pedido vivo ni entrega en main".to_string()
        )
    );
}

/// One live attempt: the row grafts to `in progress` and the ticket waits.
#[test]
fn ticket_with_a_live_attempt_derives_in_progress() {
    let t = tablero(vec![("Q-1", "T-1", "descartado")], vec![("Q-2", "T-1")]);
    assert_eq!(
        derivar_ticket(&t, "T-1", "pending", &|_| 1),
        (
            "in progress".to_string(),
            "pedido vivo o entrega sin integrar".to_string()
        )
    );
}

/// Discarded attempts and then a `closed` receipt whose commit is in main:
/// the integration decides, the ticket is `closed` (12-12: PODA-PAREJA,
/// RELEVO-REWORK and seven more derived `pending` after merging).
#[test]
fn a_closed_receipt_in_main_closes_the_ticket_past_discarded_attempts() {
    let mut t = tablero(
        vec![
            ("Q-1", "T-1", "descartado"),
            ("Q-2", "T-1", "descartado"),
            ("Q-3", "T-1", "closed"),
        ],
        vec![],
    );
    t.recibos.get_mut("Q-3").expect("Q-3").en_main = true;
    assert_eq!(derivar_ticket(&t, "T-1", "pending", &|_| 1).0, "closed");
}
