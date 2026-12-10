//! DB-CONSULTAS-B: `relay db` sobre una base de prueba (un JSON por comando).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::Value;
use std::process::Command;

/// Inbox temporal: T1 (PR 7 firmada) y un encargo a PM-x.
fn mundo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).unwrap();
    base.execute_batch(
        r#"INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) VALUES
         ('T1--PM-a--1', 'Lanzado', '{"ticket":"T1"}', 'pm', '2026-12-01T00:00:00Z', 'o1'),
         ('T1--PM-a--1', 'PrAbierta', '{"ticket":"T1","pr":7}', 'pm', '2026-12-02T00:00:00Z', 'o2'),
         ('T1--PM-a--1', 'Firmada', '{"ticket":"T1","pr":7}', 'po', '2026-12-03T00:00:00Z', 'o3');
         INSERT INTO pedidos(id, datos, ts) VALUES ('T1--PM-a--1', '{"id":"T1--PM-a--1","estado":"Firmada"}', '2026-12-03T00:00:00Z');
         INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES ('T1--PM-a--1', '{"status":"delivered","pr":7}', 'h', '.delivery', '2026-12-03T00:00:00Z');
         INSERT INTO obligaciones(pedido, dueno, nominal, abierta_ts) VALUES ('T1--PM-a--1', 'PO', 'revisar', '2026-12-02T00:00:00Z');
         INSERT INTO encargos(para, id, de, abierta_ts, objeto, head, origen) VALUES ('PM-x', 'M-1', 'PO', '2026-12-01T00:00:00Z', 'ticket:T1', 'abc', 'M-1');"#,
    )
    .unwrap();
    tmp
}

/// `relay db args... --inbox DIR`: (código, stdout).
fn db(tmp: &tempfile::TempDir, args: &[&str]) -> (i32, String) {
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .arg("db")
        .args(args)
        .arg("--inbox")
        .arg(tmp.path())
        .output()
        .unwrap();
    (
        salida.status.code().unwrap_or(99),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
    )
}

fn json(salida: &str) -> Value {
    serde_json::from_str(salida).unwrap()
}

#[test]
fn pedido_imprime_linea_estado_y_recibo() {
    let tmp = mundo();
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["estado"], "Firmada");
    assert_eq!(v["recibo"]["status"], "delivered");
    assert_eq!(v["eventos"].as_array().unwrap().len(), 3);
    let (_, truncada) = db(&tmp, &["pedido", "T1--PM-a--1", "--limite", "2"]);
    assert_eq!(json(&truncada)["eventos"].as_array().unwrap().len(), 2);
}

#[test]
fn ticket_imprime_intentos() {
    let tmp = mundo();
    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["intentos"].as_array().unwrap().len(), 1);
    assert_eq!(v["intentos"][0]["prs"], serde_json::json!([7]));
}

#[test]
fn pr_imprime_firmas_y_obligaciones() {
    let tmp = mundo();
    let (codigo, salida) = db(&tmp, &["pr", "7"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["pedidos"], serde_json::json!(["T1--PM-a--1"]));
    assert_eq!(v["firmas"][0]["actor"], "po");
    assert_eq!(v["obligaciones"][0]["dueno"], "PO");
}

#[test]
fn pendientes_exige_buzon_y_filtra() {
    let tmp = mundo();
    assert_eq!(db(&tmp, &["pendientes"]).0, 2);
    let (codigo, salida) = db(&tmp, &["pendientes", "--de", "PM-x"]);
    assert_eq!(codigo, 0);
    assert_eq!(json(&salida)["pendientes"].as_array().unwrap().len(), 1);
}

#[test]
fn esquema_lista_las_vistas() {
    let tmp = mundo();
    let (codigo, salida) = db(&tmp, &["esquema"]);
    assert_eq!(codigo, 0);
    for vista in ["v_pedido", "v_ticket", "v_pr", "v_pendientes"] {
        assert!(salida.contains(vista), "{vista} falta en esquema");
    }
}
