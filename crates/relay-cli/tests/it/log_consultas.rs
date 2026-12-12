//! DB-CONSULTAS-B: `relay db` over a test database, one JSON per command.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

// DB-CONSULTAS-B (rework TESTS-UN-BINARIO): `relay db` sobre una base de
// prueba, un JSON por comando. La semilla es SQL directa (no el camino de
// `request transition`): los comandos `pr`/`pendientes` necesitan filas
// `Firmada` y `compromiso` que esa vía no produce. Se comparte el ayudante
// `binario()` de este archivo para no duplicarlo.

/// Inbox temporal: T1 (PR 7 firmada) y un encargo a PM-x.
fn semilla_db() -> tempfile::TempDir {
    let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("sin tempdir: {e:?}"));
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path()))
        .unwrap_or_else(|e| panic!("sin base: {e}"));
    base.execute_batch(
        r#"INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) VALUES
         ('T1--PM-a--1', 'Lanzado', '{"ticket":"T1"}', 'pm', '2026-12-01T00:00:00Z', 'o1'),
         ('T1--PM-a--1', 'PrAbierta', '{"ticket":"T1","pr":7}', 'pm', '2026-12-02T00:00:00Z', 'o2'),
         ('T1--PM-a--1', 'Firmada', '{"ticket":"T1","pr":7}', 'po', '2026-12-03T00:00:00Z', 'o3');
         INSERT INTO pedidos(id, datos, ts) VALUES ('T1--PM-a--1', '{"id":"T1--PM-a--1","estado":"Firmada"}', '2026-12-03T00:00:00Z');
         INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES ('T1--PM-a--1', '{"status":"delivered","pr":7}', 'h', '.delivery', '2026-12-03T00:00:00Z');
         INSERT INTO compromiso(para, id, de, abierta_ts, objeto, head, origen) VALUES ('PM-x', 'M-1', 'PO', '2026-12-01T00:00:00Z', 'ticket:T1', 'abc', 'M-1');"#,
    )
    .unwrap_or_else(|e| panic!("sin semilla db: {e}"));
    tmp
}

/// `relay db args... --inbox DIR`: (código, stdout).
fn db(tmp: &tempfile::TempDir, args: &[&str]) -> (i32, String) {
    let salida = Command::new(binario())
        .arg("db")
        .args(args)
        .arg("--inbox")
        .arg(tmp.path())
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    (
        salida.status.code().unwrap_or(99),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
    )
}

fn json(salida: &str) -> Value {
    serde_json::from_str(salida).unwrap_or_else(|e| panic!("sin JSON: {e} en {salida}"))
}

#[test]
fn pedido_imprime_linea_estado_y_recibo() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["pedido", "T1--PM-a--1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["estado"], "Firmada");
    assert_eq!(v["recibo"]["status"], "delivered");
    assert_eq!(
        v["eventos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin eventos: {salida}"))
            .len(),
        3
    );
    let (_, truncada) = db(&tmp, &["pedido", "T1--PM-a--1", "--limite", "2"]);
    assert_eq!(
        json(&truncada)["eventos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin eventos: {truncada}"))
            .len(),
        2
    );
}

#[test]
fn ticket_imprime_intentos() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["ticket", "T1"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(
        v["intentos"]
            .as_array()
            .unwrap_or_else(|| panic!("sin intentos: {salida}"))
            .len(),
        1
    );
    assert_eq!(v["intentos"][0]["prs"], serde_json::json!([7]));
}

#[test]
fn pr_imprime_firmas() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["pr", "7"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["pedidos"], serde_json::json!(["T1--PM-a--1"]));
    assert_eq!(v["firmas"][0]["actor"], "po");
}

#[test]
fn pendientes_exige_buzon_y_filtra() {
    let tmp = semilla_db();
    assert_eq!(db(&tmp, &["pendientes"]).0, 2);
    let (codigo, salida) = db(&tmp, &["pendientes", "--de", "PM-x"]);
    assert_eq!(codigo, 0);
    assert_eq!(
        json(&salida)["pendientes"]
            .as_array()
            .unwrap_or_else(|| panic!("sin pendientes: {salida}"))
            .len(),
        1
    );
}

#[test]
fn esquema_lista_las_vistas() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["esquema"]);
    assert_eq!(codigo, 0);
    for vista in ["v_pedido", "v_ticket", "v_pr", "v_pendientes"] {
        assert!(salida.contains(vista), "{vista} falta en esquema");
    }
}
