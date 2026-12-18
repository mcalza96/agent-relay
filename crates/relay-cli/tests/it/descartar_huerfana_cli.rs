//! RUST-66 step 2 (MD-4): what `relay dev_worktree descartar` retires besides
//! the request: the gate queue rows of the request. Replaces
//! `test_gate_cola_reemplazo::DescartarTest`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{Mundo, ID};
use serde_json::json;

/// Was `DescartarTest::test_descartar_enganca_el_retiro_de_la_cola`: the
/// request's live gate rows leave the queue; other rows stay.
#[test]
fn the_live_gate_rows_of_the_request_leave_the_queue() {
    let m = Mundo::nuevo();
    let gestion = m.root.parent().unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let root = m.root.to_string_lossy().to_string();
    let fila = |id: &str, seq: u64, pedido: &str| {
        json!({"id": id, "seq": seq, "proyecto": m.app, "tipo": "entrega",
               "estado": "encolado", "root": root, "request_id": pedido})
    };
    let filas = [fila("G-1", 1, ID), fila("G-2", 2, "TK-9--PM-a--009")];
    let texto: String = filas.iter().map(|f| format!("{f}\n")).collect();
    let cola = gestion.join(".sesiones").join("gate-cola.jsonl");
    std::fs::write(&cola, texto).unwrap();
    let (code, _, err) = m.descartar(ID, "choque-pr");
    assert_eq!(code, 0, "{err}");
    let quedan = std::fs::read_to_string(&cola).unwrap();
    assert!(
        !quedan.contains("\"G-1\"") && quedan.contains("\"G-2\""),
        "{quedan}"
    );
}

/// Was `test_branch_guard::DescartarRamaCompartida`: the branch another live
/// request still holds with an open PR stays; without it, it goes.
#[test]
fn a_branch_another_live_request_holds_with_its_pr_stays() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let mut otro = m.recibo();
    otro["id"] = json!("TK-2--PM-a--002");
    otro["pr"] = json!(7);
    let ruta = m.root.join(".lanzar").join("TK-2--PM-a--002.delivery");
    std::fs::write(&ruta, otro.to_string()).unwrap();
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("descartado")),
        "{err}"
    );
    assert!(m.rama() && !m.dir.exists());
    assert!(
        err.contains("no se borra refs/heads/dev/TK-1--PM-a--001"),
        "{err}"
    );
    assert!(
        err.contains("TK-2--PM-a--002") && err.contains("#7"),
        "{err}"
    );

    let libre = Mundo::nuevo();
    libre.entregar("delivered");
    let mut cerrado = otro.clone();
    cerrado["status"] = json!("descartado");
    let ruta = libre.root.join(".lanzar").join("TK-2--PM-a--002.delivery");
    std::fs::write(ruta, cerrado.to_string()).unwrap();
    let (code, _, err) = libre.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert!(
        libre.rama() && !libre.dir.exists(),
        "a local-only tip keeps its branch: {err}"
    );
}
