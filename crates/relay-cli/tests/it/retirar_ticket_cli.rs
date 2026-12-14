//! RUST-66 step 2: `retirar_ticket` and `retirar_restos` (was `RetirarNoFinalesTest`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};
use serde_json::json;

#[test]
fn a_ticket_retires_its_undelivered_requests_once_and_keeps_its_delivery() {
    let m = Mundo::nuevo();
    let lanzar = m.root.join(".lanzar");
    let mut entrega = m.entry.clone();
    entrega["id"] = json!("TK-1--PM-a--002");
    std::fs::write(lanzar.join("log"), format!("{}\n{entrega}\n", m.entry)).unwrap();
    entrega["status"] = json!("delivered");
    std::fs::write(lanzar.join("TK-1--PM-a--002.delivery"), entrega.to_string()).unwrap();
    let mut lanzado = m.entry.clone();
    lanzado["status"] = json!("lanzado");
    std::fs::write(m.ruta(), lanzado.to_string()).unwrap();
    let retirar = || {
        m.cli(&[
            "retirar_ticket",
            "--ticket",
            "TK-1",
            "--causa",
            "premisa-falsa",
        ])
    };
    let (code, data, err) = retirar();
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (&data["retirados"], &data["conservados"]),
        (&json!([ID]), &json!(["TK-1--PM-a--002"]))
    );
    assert_eq!(
        data["ramas_conservadas"],
        json!([format!("refs/heads/dev/{ID}")]),
        "a local-only tip keeps its branch and is listed"
    );
    assert_eq!(m.recibo()["status"], "descartado");
    // FUENTE-UNICA-R4: the retired receipt lives in the table; a second
    // retire leaves that row untouched.
    let antes = m.recibo();
    assert_eq!(retirar().1["retirados"], json!([]));
    assert_eq!(m.recibo(), antes);
}

#[test]
fn the_sweep_keeps_a_branch_with_local_only_commits() {
    let m = Mundo::nuevo();
    m.entregar("superseded");
    let (code, data, err) = m.cli(&["retirar_restos", "--directorio", &m.dir.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(!m.dir.exists(), "the worktree directory goes");
    assert!(m.rama(), "the branch stays: its tip is local-only");
    assert!(
        err.contains(&format!("refs/heads/dev/{ID}")) && err.contains(&m.tip),
        "names the branch and its tip: {err}"
    );
    assert!(err.contains("se conserva la rama"), "says why: {err}");
    assert_eq!(
        data["ramas_conservadas"],
        json!([format!("refs/heads/dev/{ID}")])
    );
}

#[test]
fn the_sweep_deletes_a_branch_whose_tip_reached_main() {
    let m = Mundo::nuevo();
    m.entregar("superseded");
    correr(
        &m.app,
        "git",
        &["merge", "-q", "--ff-only", &format!("dev/{ID}")],
    );
    correr(&m.app, "git", &["push", "-q", "origin", "main"]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
    let (code, data, err) = m.cli(&["retirar_restos", "--directorio", &m.dir.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(!m.dir.exists() && !m.rama(), "tip in main: all goes");
    assert_eq!(data["ramas_conservadas"], json!([]));
}

#[test]
fn the_sweep_deletes_a_branch_backed_up_on_a_non_main_remote() {
    let m = Mundo::nuevo();
    m.entregar("superseded");
    correr(
        &m.app,
        "git",
        &["push", "-q", "origin", &format!("dev/{ID}")],
    );
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
    let (code, data, err) = m.cli(&["retirar_restos", "--directorio", &m.dir.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(!m.dir.exists() && !m.rama(), "tip on a remote: all goes");
    assert_eq!(data["ramas_conservadas"], json!([]));
}
