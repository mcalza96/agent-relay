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

/// Attempts of `T-1` in launch order; a `closed` one is in main.
fn attempts(receipts: &[serde_json::Value]) -> Vec<Entrega> {
    receipts
        .iter()
        .enumerate()
        .map(|(n, datos)| {
            entrega(
                &format!("T-1--2026121512000{n}"),
                datos.clone(),
                datos["status"] == "closed",
            )
        })
        .collect()
}

fn state_of(receipts: &[serde_json::Value], parts: usize) -> String {
    derivar(
        "T-1",
        "in progress 2026-12-15",
        &attempts(receipts),
        NO_LAUNCHES,
        parts,
        false,
    )
    .0
}

/// The real T-RUST-19AK sequence: an attempt that fell after the
/// integration delivered nothing, so the row stays closed.
#[test]
fn a_fallen_attempt_does_not_hide_the_integrated_one() {
    let fallen = json!({"status": "sin_entrega", "motivo": "lanzado sin dev 600s"});
    let closed = json!({"status": "closed", "commit": "4adf6f2ba630"});
    let superseded = json!({"status": "superseded"});
    assert_eq!(
        state_of(&[superseded, closed.clone(), fallen.clone()], 1),
        "closed"
    );
    // Neither do several falls, nor one after every declared part is in.
    assert_eq!(
        state_of(&[closed.clone(), fallen.clone(), fallen.clone()], 1),
        "closed"
    );
    assert_eq!(state_of(&[closed.clone(), closed, fallen], 2), "closed");
}

/// Without an integrated attempt covering the declared parts, the fallen
/// one still decides the row.
#[test]
fn a_fallen_attempt_decides_while_the_work_is_not_all_integrated() {
    let fallen = json!({"status": "sin_entrega"});
    let closed = json!({"status": "closed", "commit": "4adf6f2ba630"});
    let returned = json!({"status": "delivered", "commit": "039049d2b02d", "pr": 7,
        "revision": {"veredicto": "devuelve", "commit": "039049d2b02d"}});
    assert_eq!(state_of(std::slice::from_ref(&returned), 1), "returned");
    assert_eq!(state_of(std::slice::from_ref(&fallen), 1), "in progress");
    assert_eq!(state_of(&[returned, fallen.clone()], 1), "in progress");
    assert_eq!(state_of(&[closed, fallen], 2), "in progress");
}

/// A fallen receipt that carries a commit holds work: it still decides.
#[test]
fn a_fallen_attempt_with_a_commit_still_decides() {
    let closed = json!({"status": "closed", "commit": "4adf6f2ba630"});
    let with_commit = json!({"status": "sin_entrega", "commit": "039049d2b02d"});
    assert_eq!(state_of(&[closed, with_commit], 1), "in progress");
}

/// The order of the attempts does not matter: one that fell before the
/// integrated one is not a delivered part either.
#[test]
fn a_fallen_attempt_is_never_a_delivered_part() {
    let fallen = json!({"status": "sin_entrega"});
    let closed = json!({"status": "closed", "commit": "4adf6f2ba630"});
    assert_eq!(state_of(&[fallen.clone(), closed.clone()], 1), "closed");
    assert_eq!(
        state_of(&[fallen, closed.clone()], 2),
        state_of(std::slice::from_ref(&closed), 2)
    );
    assert_ne!(state_of(&[closed], 2), "closed");
}
