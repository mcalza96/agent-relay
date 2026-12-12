//! RUST-66 step 2: `retirar_ticket` and `retirar_restos` (was `RetirarNoFinalesTest`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{Mundo, ID};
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
    assert_eq!(m.recibo()["status"], "descartado");
    // FUENTE-UNICA-R4: the retired receipt lives in the table; a second
    // retire leaves that row untouched.
    let antes = m.recibo();
    assert_eq!(retirar().1["retirados"], json!([]));
    assert_eq!(m.recibo(), antes);
}

#[test]
fn the_sweep_retires_a_dead_worktree_and_its_branch_by_its_marker() {
    let m = Mundo::nuevo();
    m.entregar("superseded");
    let (code, _, err) = m.cli(&["retirar_restos", "--directorio", &m.dir.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(!m.dir.exists() && !m.rama());
}
