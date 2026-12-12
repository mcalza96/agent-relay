//! FUENTE-UNICA step 2: hand decisions (`ticket.decidido` events, here
//! as `reunir::Decision` inputs) govern the written state exactly like
//! the State cell did; a reactivation decision stops governing.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_board::reunir::{derivar_ticket, Decision, Recibo, Tablero};
use std::collections::{BTreeMap, BTreeSet};

fn tablero(decisiones: Vec<(&str, &str, &str, &str)>) -> Tablero {
    let mut ds = BTreeMap::new();
    for (ticket, estado, nota, fecha) in decisiones {
        ds.insert(
            ticket.to_string(),
            Decision {
                estado: estado.to_string(),
                nota: nota.to_string(),
                fecha: fecha.to_string(),
            },
        );
    }
    Tablero {
        filas: Vec::new(),
        decisiones: ds,
        recibos: BTreeMap::new(),
        lanzamientos: Vec::new(),
        vivos: BTreeSet::new(),
        trailers: BTreeSet::new(),
    }
}

#[test]
fn a_dropped_decision_sticks_even_when_the_cell_says_pending() {
    let t = tablero(vec![(
        "T-1",
        "dropped",
        "superseded",
        "2026-12-10T00:00:00Z",
    )]);
    assert_eq!(
        derivar_ticket(&t, "T-1", "pending 2026-12-09", &|_| 1).0,
        "dropped"
    );
}

#[test]
fn a_deferred_decision_sticks_without_any_receipt() {
    let t = tablero(vec![("T-1", "deferred", "", "2026-12-10")]);
    assert_eq!(derivar_ticket(&t, "T-1", "pending", &|_| 1).0, "deferred");
}

#[test]
fn a_reactivation_decision_returns_the_ticket_to_derivation() {
    // Reactivation records the derived state itself: nothing sticky
    // governs any more, so with no receipts the ticket derives pending.
    let t = tablero(vec![(
        "T-1",
        "pending",
        "reactivado: retoma el trabajo",
        "2026-12-11T00:00:00Z",
    )]);
    assert_eq!(
        derivar_ticket(&t, "T-1", "deferred 2026-12-10", &|_| 1).0,
        "pending"
    );
}

#[test]
fn a_returned_decision_holds_until_a_posterior_launch() {
    let mut t = tablero(vec![("T-1", "returned", "revise", "2026-12-10T00:00:00Z")]);
    assert_eq!(derivar_ticket(&t, "T-1", "pending", &|_| 1).0, "returned");
    t.lanzamientos
        .push(serde_json::json!({"id": "X-1", "ticket": "T-1", "ts": "2026-12-12"}));
    t.vivos.insert("X-1".to_string());
    // A posterior live launch wins over the returned mark, like the
    // written `returned FECHA` cell did.
    assert_eq!(
        derivar_ticket(&t, "T-1", "pending", &|_| 1).0,
        "in progress"
    );
}

#[test]
fn without_a_decision_the_cell_still_governs() {
    // Characterization of the pre-S2 behavior the migration keeps for
    // gestiones whose DB has no decisions yet.
    let t = tablero(vec![]);
    assert_eq!(
        derivar_ticket(&t, "T-1", "dropped 2026-12-09 (nota)", &|_| 1).0,
        "dropped"
    );
    let _ = Recibo {
        id: String::new(),
        ticket: String::new(),
        datos: serde_json::Value::Null,
        en_main: false,
    };
}
