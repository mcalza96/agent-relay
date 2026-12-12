//! FUENTE-UNICA-S6 characterization, post-cut: `Cierra:` trailers no
//! longer close tickets — there is no trailer input at all. Closure comes
//! from the forge `pr_closed` verdict, a merge in main, or covering
//! deliveries. (Pre-cut, a trailer closed the ticket even with no merge;
//! the mechanism is dead: no writer left, so the read is cut.)
//!
//! These tests pin the lock: the derivation answers `closed` for a forge
//! close and stays open without one.

use relay_board::derivar::{derivar, Entrega, Lanzamiento};
use serde_json::json;

fn entrega(id: &str) -> Entrega {
    Entrega {
        id: id.to_string(),
        datos: json!({"id": id, "status": "delivered", "pr": 9}),
        en_main: false,
    }
}

#[test]
fn forge_close_marks_the_ticket_closed_without_a_merge_in_main() {
    // CUT (S6): the `trailer_closed` parameter is gone; `pr_closed` stays.
    let (derivado, _) = derivar(
        "T-1",
        "reported 2026-12-09",
        &[entrega("T-1--a")],
        &[],
        1,
        true,
    );
    assert_eq!(derivado, "closed");
}

#[test]
fn without_forge_close_or_merge_the_ticket_stays_reported() {
    // CUT (S6): no trailer input can close this any more.
    let lanz: Vec<Lanzamiento> = Vec::new();
    let (derivado, _) = derivar(
        "T-1",
        "reported 2026-12-09",
        &[entrega("T-1--a")],
        &lanz,
        1,
        false,
    );
    assert_eq!(derivado, "reported");
}
