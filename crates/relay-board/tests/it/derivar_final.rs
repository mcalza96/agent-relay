//! A final receipt never decides the row: a discarded attempt's
//! `pr_abierta` cannot derive `reported`, and a merged attempt derives
//! `closed` even when its commit is not an ancestor of main (squash merge).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_board::derivar::{derivar, Entrega, Lanzamiento};
use serde_json::json;

fn entrega(id: &str, datos: serde_json::Value, en_main: bool) -> Entrega {
    Entrega {
        id: id.to_string(),
        datos,
        en_main,
    }
}

const NO_LAUNCHES: &[Lanzamiento] = &[];

/// (a) The discarded attempt sorts last and keeps the PR number, but the
/// merged attempt before it is the one that decides: `closed`, not
/// `reported`.
#[test]
fn a_discarded_last_receipt_with_a_pr_does_not_hide_the_earlier_merge() {
    let entregas = vec![
        entrega(
            "T-1--20261216123708",
            json!({"id": "T-1--20261216123708", "ticket": "T-1",
                   "status": "mergeado", "pr": 1921}),
            false,
        ),
        entrega(
            "T-1--20261216142647",
            json!({"id": "T-1--20261216142647", "ticket": "T-1",
                   "status": "descartado", "pr": 1921, "pr_abierta": 1921}),
            false,
        ),
    ];
    let (derivado, _) = derivar(
        "T-1",
        "reported 2026-12-19",
        &entregas,
        NO_LAUNCHES,
        1,
        false,
    );
    assert_eq!(derivado, "closed");
}

/// (b) Without a merge, the discarded receipt's `pr_abierta` derives
/// nothing: no attempt left means `pending`, never `reported`.
#[test]
fn a_discarded_receipt_with_a_pr_does_not_derive_reported() {
    let entregas = vec![entrega(
        "T-1--20261216142647",
        json!({"id": "T-1--20261216142647", "ticket": "T-1",
               "status": "descartado", "pr": 1921, "pr_abierta": 1921}),
        false,
    )];
    let (derivado, _) = derivar("T-1", "pending", &entregas, NO_LAUNCHES, 1, false);
    assert_eq!(derivado, "pending");
}

/// (c) The lock on the real case: WIN-CI-BLOQUEANTE merged in #1921 (a
/// squash, so the PR head is not an ancestor of main), and the last
/// attempt, discarded, still carries the PR number.
#[test]
fn the_win_ci_bloqueante_row_derives_closed_from_its_real_receipts() {
    let entregas = vec![
        entrega(
            "WIN-CI-BLOQUEANTE--PM-ejecutable--20261216123708-46114",
            json!({
                "id": "WIN-CI-BLOQUEANTE--PM-ejecutable--20261216123708-46114",
                "ticket": "WIN-CI-BLOQUEANTE",
                "status": "mergeado",
                "pr": 1921,
                "pr_abierta": 1921,
                "commit": "4adf6f2ba630627245b24546b12f2d91b775cb5e",
            }),
            false,
        ),
        entrega(
            "WIN-CI-BLOQUEANTE--PM-ejecutable--20261216142647-69523",
            json!({
                "id": "WIN-CI-BLOQUEANTE--PM-ejecutable--20261216142647-69523",
                "ticket": "WIN-CI-BLOQUEANTE",
                "status": "descartado",
                "pr": 1921,
                "pr_abierta": 1921,
                "commit": "039049d2b02d95201540eaca82ad7b53317a89d2",
            }),
            false,
        ),
    ];
    let (derivado, motivo) = derivar(
        "WIN-CI-BLOQUEANTE",
        "reported (auto: PR registrada abierta en el recibo) 2026-12-19",
        &entregas,
        NO_LAUNCHES,
        1,
        false,
    );
    assert_eq!(
        (derivado.as_str(), motivo.as_str()),
        ("closed", "entrega en origin/main")
    );
}
