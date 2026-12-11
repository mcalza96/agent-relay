//! RUST-67: `relay log --payload-json` sirve las consultas a la proyeccion.
//!
//! En main `log` solo entiende `import|verify`: estos tests fallan ahi con
//! el codigo de salida (2) en la asercion, no con un error de compilacion.
//! La semilla entra por el camino real (`request transition`, RUST-22).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Escribe un recibo `.delivery` por el escritor unico. Falla si no sale 0.
fn transicionar(inbox: &Path, id: &str, status: &str, pr: i64, linea: Option<&str>) {
    let ruta = inbox.join(".lanzar").join(format!("{id}.delivery"));
    let mut datos = serde_json::json!({
        "id": id, "status": status, "pr": pr,
        "_ruta": ruta.to_string_lossy(),
    });
    if let Some(linea) = linea {
        datos["linea"] = serde_json::Value::String(linea.to_string());
    }
    if status == "closed" {
        // B2: closing without a verified withdrawal needs the explicit mark.
        datos["sin_merge"] = serde_json::Value::Bool(true);
    }
    let carga = serde_json::json!({
        "id": id, "datos": datos,
        "inbox": inbox.to_string_lossy(), "origen": "test-log-consultas",
    });
    let salida = Command::new(binario())
        .args([
            "request",
            "transition",
            "--payload-json",
            &serde_json::to_string(&carga).unwrap_or_default(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    assert_eq!(
        salida.status.code(),
        Some(0),
        "transition {id}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

/// Una consulta del puente: `(rc, stdout recortado)`.
fn consulta(carga: &serde_json::Value) -> (Option<i32>, String) {
    let salida = Command::new(binario())
        .args([
            "log",
            "--payload-json",
            &serde_json::to_string(carga).unwrap_or_default(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("sin binario: {e:?}"));
    let texto = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    (salida.status.code(), texto)
}

fn semilla() -> tempfile::TempDir {
    let temporal = tempfile::TempDir::new().unwrap_or_else(|e| panic!("sin tempdir: {e:?}"));
    let inbox = temporal.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap_or_else(|e| panic!("sin .lanzar: {e:?}"));
    transicionar(&inbox, "P1", "delivered", 7, Some("x"));
    transicionar(&inbox, "P2", "delivered", 7, None);
    transicionar(&inbox, "P3", "encolado", 7, Some("y"));
    transicionar(&inbox, "P4", "closed", 7, Some("x"));
    temporal
}

fn con_inbox(temporal: &tempfile::TempDir, op: &str, pr: Option<i64>) -> serde_json::Value {
    let mut carga = serde_json::json!({
        "op": op,
        "inbox": temporal.path().join("inbox").to_string_lossy(),
    });
    if let Some(pr) = pr {
        carga["pr"] = serde_json::json!(pr);
    }
    carga
}

#[test]
fn pedidos_de_pr_une_solo_los_delivered() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.pedidos_de_pr", Some(7)));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"ids":["P1","P2"]}"#);
}

#[test]
fn vivos_excluye_el_cerrado() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.vivos", None));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"ids":["P1","P2","P3"]}"#);
}

#[test]
fn por_linea_agrupa_los_no_finales() {
    let temporal = semilla();
    let (rc, texto) = consulta(&con_inbox(&temporal, "consultas.por_linea", None));
    assert_eq!(rc, Some(0), "{texto}");
    assert_eq!(texto, r#"{"por_linea":{"x":["P1"],"y":["P3"]}}"#);
}

#[test]
fn op_desconocido_es_mal_uso() {
    let temporal = semilla();
    let (rc, _) = consulta(&con_inbox(&temporal, "consultas.no_existe", None));
    assert_eq!(rc, Some(2));
}

// DB-CONSULTAS-B (rework TESTS-UN-BINARIO): `relay db` sobre una base de
// prueba, un JSON por comando. La semilla es SQL directa (no el camino de
// `request transition`): los comandos `pr`/`pendientes` necesitan filas
// `Firmada`, `obligaciones` y `encargos` que esa vía no produce. Se comparte
// el ayudante `binario()` de este archivo para no duplicarlo.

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
         INSERT INTO obligaciones(pedido, dueno, nominal, abierta_ts) VALUES ('T1--PM-a--1', 'PO', 'revisar', '2026-12-02T00:00:00Z');
         INSERT INTO encargos(para, id, de, abierta_ts, objeto, head, origen) VALUES ('PM-x', 'M-1', 'PO', '2026-12-01T00:00:00Z', 'ticket:T1', 'abc', 'M-1');"#,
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
fn pr_imprime_firmas_y_obligaciones() {
    let tmp = semilla_db();
    let (codigo, salida) = db(&tmp, &["pr", "7"]);
    assert_eq!(codigo, 0);
    let v = json(&salida);
    assert_eq!(v["pedidos"], serde_json::json!(["T1--PM-a--1"]));
    assert_eq!(v["firmas"][0]["actor"], "po");
    assert_eq!(v["obligaciones"][0]["dueno"], "PO");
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
