//! MOTOR-ORIGEN-UNICO: every receipt the motor projects is its own event.
//! A fixed `origen` made the second projection fail with
//! `UNIQUE constraint failed: eventos.origen` (PUENTES-MUERTOS and
//! RUST-84A-OBSERVAR, 2026-12-07 23:50).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::avanzar::Efectos;
use relay_engine::motor_real::EfectosReal;
use serde_json::json;

fn recibo(inbox: &std::path::Path, id: &str) {
    let r = json!({"id": id, "status": "delivered", "project": "/x", "pr": null});
    std::fs::write(inbox.join(format!(".lanzar/{id}.delivery")), r.to_string()).unwrap();
}

#[test]
fn two_projections_in_a_row_never_collide() {
    let d = tempfile::tempdir().unwrap();
    let inbox = std::fs::canonicalize(d.path()).unwrap();
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    for id in ["A--PM-x--1", "B--PM-x--2"] {
        recibo(&inbox, id);
    }
    let mut e = EfectosReal {
        inbox: inbox.clone(),
        cuando: "2026-12-07T23:50:08Z".into(),
        avisos: Vec::new(),
    };
    for (id, pr) in [
        ("A--PM-x--1", 1252),
        ("B--PM-x--2", 1253),
        ("A--PM-x--1", 1254),
    ] {
        let fila = e
            .proyectar(&json!({"id": id}), json!({"pr": pr}), &[])
            .unwrap_or_else(|err| panic!("{id}: {err}"));
        assert_eq!(fila["pr"], pr, "{fila}");
    }
}
