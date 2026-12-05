//! RUST-67: `pedidos_de_pr`, `vivos` y `por_linea` sobre la proyeccion.
//!
//! Sin barrido cuadratico: cada consulta usa su indice de expresion
//! (`esquema.rs`) y `EXPLAIN QUERY PLAN` lo clava. La paridad con
//! `core.records` se capturo en Python sobre la misma fixture (ver
//! `paridad_*`): el Rust debe reproducirla.

use relay_log::{conectar, pedidos_de_pr, por_linea, ruta_db, vivos};
use serde_json::json;
use std::collections::BTreeMap;
use std::fmt::Debug;
use tempfile::tempdir;

/// Tests sin `unwrap`/`expect`: el lint del workspace los prohibe aqui.
fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("fallo: {error:?}"),
    }
}

/// Fixture de paridad (los mismos 7 `.delivery` leidos por Python).
/// `(id, datos)`: el sufijo es `.delivery` salvo `H`, que es `.json`.
fn fixture() -> Vec<(&'static str, serde_json::Value, &'static str)> {
    vec![
        (
            "A",
            json!({"id": "A", "status": "delivered", "pr": 7, "linea": "x"}),
            ".delivery",
        ),
        (
            "B",
            json!({"id": "B", "status": "delivered", "pr": 7}),
            ".delivery",
        ),
        (
            "C",
            json!({"id": "C", "status": "delivered", "pr": 8, "linea": "x"}),
            ".delivery",
        ),
        (
            "D",
            json!({"id": "D", "status": "encolado", "pr": 7, "linea": "y"}),
            ".delivery",
        ),
        (
            "E",
            json!({"id": "E", "status": "closed", "pr": 7, "linea": "x"}),
            ".delivery",
        ),
        (
            "F",
            json!({"id": "F", "status": "descartado", "pr": 8}),
            ".delivery",
        ),
        (
            "G",
            json!({"id": "G", "status": "delivered", "pr": 7, "linea": "y"}),
            ".delivery",
        ),
        (
            "H",
            json!({"id": "H", "status": "delivered", "pr": 7}),
            ".json",
        ),
    ]
}

/// Base temporal con la fixture en `recibos` (fila por recibo vigente).
fn base() -> (tempfile::TempDir, rusqlite::Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    for (id, datos, sufijo) in fixture() {
        valor(base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, datos.to_string(), "h", sufijo, "2026-12-05T00:00:00Z"],
        ));
    }
    (temporal, base)
}

#[test]
fn pedidos_de_pr_devuelve_los_delivered_de_la_pr() {
    let (_tmp, base) = base();
    assert_eq!(valor(pedidos_de_pr(&base, 7)), vec!["A", "B", "G"]);
    assert_eq!(valor(pedidos_de_pr(&base, 8)), vec!["C"]);
    assert_eq!(valor(pedidos_de_pr(&base, 9)), Vec::<String>::new());
}

#[test]
fn vivos_excluye_los_finales_y_el_no_vigente() {
    let (_tmp, base) = base();
    assert_eq!(valor(vivos(&base)), vec!["A", "B", "C", "D", "G"]);
}

#[test]
fn por_linea_agrupa_los_no_finales_con_linea() {
    let (_tmp, base) = base();
    let mut esperado = BTreeMap::new();
    esperado.insert("x".to_string(), vec!["A".to_string(), "C".to_string()]);
    esperado.insert("y".to_string(), vec!["D".to_string(), "G".to_string()]);
    assert_eq!(valor(por_linea(&base)), esperado);
}

/// Salida textual de `EXPLAIN QUERY PLAN` para la consulta dada.
fn plan(base: &rusqlite::Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> String {
    let mut consulta = valor(base.prepare(&format!("EXPLAIN QUERY PLAN {sql}")));
    let filas: Vec<String> = valor(
        consulta
            .query_map(p, |fila| {
                let detalle: String = fila.get(3)?;
                Ok(detalle)
            })
            .and_then(|filas| filas.collect::<Result<Vec<_>, _>>()),
    );
    filas.join(" | ")
}

#[test]
fn planes_tocan_como_maximo_o_resultado() {
    let (_tmp, base) = base();
    let select_pr = "SELECT id FROM recibos WHERE sufijo = '.delivery'
        AND json_extract(datos, '$.pr') = ?1
        AND json_extract(datos, '$.status') = 'delivered'";
    let select_vivos = "SELECT id FROM recibos WHERE sufijo = '.delivery'
        AND json_extract(datos, '$.status') NOT IN ('closed', 'descartado', 'superseded', 'dropped')";
    let select_linea = "SELECT id FROM recibos WHERE sufijo = '.delivery'
        AND json_extract(datos, '$.status') NOT IN ('closed', 'descartado', 'superseded', 'dropped')
        AND json_extract(datos, '$.linea') IS NOT NULL";
    for (nombre, sql, parametros) in [
        ("pr", select_pr, rusqlite::params![7i64]),
        ("vivos", select_vivos, rusqlite::params![]),
        ("linea", select_linea, rusqlite::params![]),
    ] {
        let detalle = plan(&base, sql, parametros);
        assert!(
            detalle.contains("USING INDEX"),
            "{nombre} sin indice: {detalle}"
        );
        assert!(
            !detalle.contains("SCAN recibos"),
            "{nombre} barre la tabla: {detalle}"
        );
    }
}

/// Paridad con `core.records` sobre la fixture (capturada en Python antes de
/// borrarlo; el `H.json` no vigente no sale en ninguna).
#[test]
fn paridad_con_python_sobre_la_fixture() {
    let (_tmp, base) = base();
    let grupos = valor(por_linea(&base));
    let texto = valor(serde_json::to_string(&json!({
        "pedidos_de_pr_7": valor(pedidos_de_pr(&base, 7)),
        "pedidos_de_pr_8": valor(pedidos_de_pr(&base, 8)),
        "pedidos_de_pr_9": valor(pedidos_de_pr(&base, 9)),
        "vivos": valor(vivos(&base)),
        "por_linea": grupos,
    })));
    insta::assert_snapshot!(texto, @r###"{"pedidos_de_pr_7":["A","B","G"],"pedidos_de_pr_8":["C"],"pedidos_de_pr_9":[],"por_linea":{"x":["A","C"],"y":["D","G"]},"vivos":["A","B","C","D","G"]}"###);
}
