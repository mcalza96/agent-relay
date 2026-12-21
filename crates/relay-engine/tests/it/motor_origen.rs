//! MOTOR-ORIGEN-UNICO: every receipt the motor projects is its own event.
//! A fixed `origen` made the second projection fail with
//! `UNIQUE constraint failed: eventos.origen` (PUENTES-MUERTOS and
//! RUST-84A-OBSERVAR, 2026-12-07 23:50).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::avanzar::Efectos;
use relay_engine_motor::motor_real::EfectosReal;
use serde_json::json;

fn recibo(inbox: &std::path::Path, id: &str) {
    let r = json!({"id": id, "status": "delivered", "project": "/x", "pr": null});
    std::fs::write(inbox.join(format!(".lanzar/{id}.delivery")), r.to_string()).unwrap();
}

#[test]
fn two_projections_in_a_row_never_collide() {
    let d = tempfile::tempdir().unwrap();
    let inbox = relay_core::fs::canonical(d.path()).unwrap();
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    for id in ["A--PM-x--1", "B--PM-x--2"] {
        recibo(&inbox, id);
    }
    let mut e = EfectosReal {
        inbox: inbox.clone(),
        cuando: "2026-12-07T23:50:08Z".into(),
        avisos: Vec::new(),
    };
    // The third projection restates A's own PR: one PR per order (I1), so
    // a different number would now fail closed instead of overwriting.
    for (id, pr) in [
        ("A--PM-x--1", 1252),
        ("B--PM-x--2", 1253),
        ("A--PM-x--1", 1252),
    ] {
        let fila = e
            .proyectar(&json!({"id": id}), json!({"pr": pr}), &[])
            .unwrap_or_else(|err| panic!("{id}: {err}"));
        assert_eq!(fila["pr"], pr, "{fila}");
    }
}

#[test]
fn a_launched_receipt_in_delivery_keeps_what_the_motor_projects() {
    // The launcher writes `lanzado` straight into `.delivery`; the motor's
    // projection must land where the reader reads, or a projected field
    // never sticks and the rule re-fires forever (MEC_OP, 12-11).
    let d = tempfile::tempdir().unwrap();
    let inbox = relay_core::fs::canonical(d.path()).unwrap();
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let id = "T--PM-x--1";
    let r = json!({"id": id, "status": "lanzado", "project": "/x", "commit": null});
    std::fs::write(inbox.join(format!(".lanzar/{id}.delivery")), r.to_string()).unwrap();
    let mut e = EfectosReal {
        inbox: inbox.clone(),
        cuando: "2026-12-11T18:30:00Z".into(),
        avisos: Vec::new(),
    };
    e.proyectar(&json!({"id": id}), json!({"proyeccion": 1}), &[])
        .unwrap();
    // FUENTE-UNICA-R4: the motor projects the row only; read it back there.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let docs = relay_log::mostrar_recibos(Some(&base), &inbox, &[pid]).unwrap();
    let leido: serde_json::Value = docs.get(id).cloned().flatten().expect("projected row");
    assert_eq!(leido["proyeccion"], 1, "{leido}");
    let segunda = e
        .proyectar(&json!({"id": id}), json!({"marca": true}), &[])
        .unwrap();
    assert_eq!(
        segunda["proyeccion"], 1,
        "the second read sees the first write"
    );
    assert!(
        segunda.get("_ruta").is_none(),
        "the hint never reaches the receipt"
    );
}
