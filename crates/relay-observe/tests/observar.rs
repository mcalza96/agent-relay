#![forbid(unsafe_code)]

//! Paridad de `observar` contra Python (RUST-84C).
//!
//! Las fixtures bajo `tests/fixtures/observar/` salen del Python actual
//! (scripts de captura en `/tmp/captura_*.py`): el mismo drenado alimenta al
//! nativo y la salida debe coincidir byte por byte. Cada test falla con una
//! aserción sobre el valor esperado, no con un error de carga.

use relay_observe::observar::{ejecutar_op, fila_indicador, indicadores, INDICADORES};
use serde_json::Value;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("observar")
}

fn lee(nombre: &str) -> String {
    std::fs::read_to_string(fixtures().join(nombre)).expect("fixture")
}

fn contexto() -> Value {
    serde_json::from_str(&lee("contexto.json")).expect("contexto")
}

#[test]
fn tabla_reproduce_al_python() {
    let sal = indicadores(&contexto());
    let texto = lee("tabla.txt");
    let esperadas: Vec<&str> = texto.lines().skip(1).collect();
    let lineas: Vec<&str> = sal["lineas"]
        .as_array()
        .expect("lineas")
        .iter()
        .map(|v| v.as_str().expect("str"))
        .collect();
    assert_eq!(lineas, esperadas);
}

#[test]
fn snapshot_reproduce_al_python() {
    let sal = indicadores(&contexto());
    let esperado: Value = serde_json::from_str(&lee("snapshot.json")).expect("snapshot");
    assert_eq!(sal["snapshot"], esperado);
}

#[test]
fn snapshot_marca_ciegos_y_sin_datos() {
    let snap = indicadores(&contexto())["snapshot"].clone();
    assert_eq!(snap["candados_neto"]["valor"], Value::from(1));
    assert_eq!(snap["candados_neto"]["n"], Value::from(1));
    assert!(snap["candados_neto"]["ciego"] == Value::Bool(false));
    assert!(snap["cola_en_curso"]["ciego"] == Value::Bool(true));
    assert!(snap["tope_merge"]["valor"].is_null());
    assert_eq!(snap["cierre"]["valor"], Value::from(3));
    assert_eq!(snap["espera_decision_dueno"]["valor"], Value::from(0.0));
    assert_eq!(snap["wake_total"]["valor"], Value::from(2));
    assert_eq!(snap["ack_mediana_s"]["valor"], Value::from(1050.0));
}

#[test]
fn tabla_tiene_una_linea_por_numero() {
    let sal = indicadores(&contexto());
    let n = INDICADORES.iter().filter(|i| i.num.is_some()).count();
    assert_eq!(sal["lineas"].as_array().expect("lineas").len(), n);
}

#[test]
fn fila_indicador_suelta_coincide() {
    let f = fila_indicador(&contexto(), "candados_neto");
    assert_eq!(f, serde_json::json!({"valor": 1, "n": 1, "ciego": false}));
    let ciega = fila_indicador(&contexto(), "cola_en_curso");
    assert_eq!(
        ciega,
        serde_json::json!({"valor": null, "n": 0, "ciego": true})
    );
    let rota = fila_indicador(&contexto(), "no-existe");
    assert_eq!(rota["ciego"], Value::Bool(true));
}

#[test]
fn gates_resumen_top_y_mixtos() {
    let ctx = contexto();
    let filas = ctx["gates_ev"].as_array().expect("gates_ev").clone();
    let r =
        ejecutar_op(&serde_json::json!({"op": "gates-resumen", "filas": filas})).expect("resumen");
    assert_eq!(r["rojos"], Value::from(7));
    assert_eq!(r["sin_fallos"], Value::from(4));
    assert_eq!(
        r["top_fallos"][0],
        serde_json::json!({"test": "FAIL: test_x", "n": 2})
    );
    assert_eq!(r["arboles_mixtos"], Value::from(0));
    assert_eq!(r["arboles"], Value::from(4));
}

#[test]
fn dev_filas_reproducen_al_python() {
    let pedidos: Value = serde_json::from_str(&lee("devs-payload.json")).expect("payload");
    let sal =
        ejecutar_op(&serde_json::json!({"op": "dev-filas", "pedidos": pedidos})).expect("filas");
    let esperadas: Value = serde_json::from_str(&lee("devs-filas.json")).expect("filas");
    assert_eq!(sal["filas"], esperadas);
}

#[test]
fn dev_atribucion_costos_y_relecturas() {
    let pedidos: Value = serde_json::from_str(&lee("devs-payload.json")).expect("payload");
    let sal =
        ejecutar_op(&serde_json::json!({"op": "dev-filas", "pedidos": pedidos})).expect("filas");
    let filas = sal["filas"].as_array().expect("filas");
    let por_ticket = |t: &str| filas.iter().find(|f| f["ticket"] == t).expect(t).clone();
    let a = por_ticket("T-A");
    let b = por_ticket("T-B");
    let c = por_ticket("T-C");
    assert_eq!(a["estado"], Value::from("ok"));
    assert_eq!(
        a["herramientas"]["read"],
        serde_json::json!({"llamadas": 3, "bytes": 600, "promedio": 200.0})
    );
    assert_eq!(
        a["costo"],
        serde_json::json!({"total": 400, "read": 400, "tests": 0, "resto": 0})
    );
    assert_eq!(
        a["relecturas"],
        serde_json::json!({"turnos": 2, "archivos": ["/repo/src/app.py"]})
    );
    assert_eq!(
        a["contexto"],
        serde_json::json!({"primero": 17000, "p50": 50000, "max": 89000, "ultimo": 50000})
    );
    assert_eq!(
        a["tokens"],
        serde_json::json!({"entrada": 600, "cache": 136000, "salida": 180, "razonamiento": 60})
    );
    assert_eq!(a["turnos"], Value::from(3));
    assert_eq!(a["duracion_s"], Value::from(2.5));
    assert_eq!(
        b["tests"],
        serde_json::json!({"corridas": 2, "bytes": 3000})
    );
    assert_eq!(
        b["costo"],
        serde_json::json!({"total": 1000, "read": 0, "tests": 1000, "resto": 0})
    );
    assert_eq!(b["resultado"], Value::from("devuelto"));
    assert_eq!(c["estado"], Value::from("sin datos"));
    assert!(c["tokens"]["entrada"].is_null());
    assert_eq!(c["resultado"], Value::from("en curso"));
}

#[test]
fn dev_tabla_reproduce_al_python() {
    let filas: Value = serde_json::from_str(&lee("devs-filas.json")).expect("filas");
    let sal = ejecutar_op(&serde_json::json!({
        "op": "dev-tabla", "filas": filas,
        "gestion": "/gestion", "detalle": "observabilidad/devs-FIJA.jsonl",
    }))
    .expect("tabla");
    assert_eq!(sal["texto"].as_str().expect("texto"), lee("devs-tabla.txt"));
}

#[test]
fn dev_tabla_no_pasa_de_2kb() {
    let filas: Value = serde_json::from_str(&lee("devs-filas.json")).expect("filas");
    let muchas: Vec<Value> = (0..50)
        .flat_map(|_| filas.as_array().expect("filas").clone())
        .collect();
    let sal = ejecutar_op(&serde_json::json!({
        "op": "dev-tabla", "filas": muchas,
        "gestion": "/gestion", "detalle": "observabilidad/devs-FIJA.jsonl",
    }))
    .expect("tabla");
    let texto = sal["texto"].as_str().expect("texto");
    assert!(texto.len() <= 2048, "{}", texto.len());
    assert!(texto.contains("T-B 1000"));
}

#[test]
fn tokens_casos_reproducen_al_python() {
    let casos: Value = serde_json::from_str(&lee("tokens-casos.json")).expect("casos");
    for caso in casos.as_array().expect("casos") {
        let sal = ejecutar_op(&caso["payload"]).expect("tokens-dif");
        assert_eq!(sal["dif"], caso["esperado"]["dif"], "{}", caso["nombre"]);
        assert_eq!(
            sal["hueco"], caso["esperado"]["hueco"],
            "{}",
            caso["nombre"]
        );
        assert_eq!(
            sal["desde"], caso["esperado"]["desde"],
            "{}",
            caso["nombre"]
        );
        assert_eq!(
            sal["hasta"], caso["esperado"]["hasta"],
            "{}",
            caso["nombre"]
        );
        assert_eq!(
            sal["escribir"], caso["esperado"]["escribir"],
            "{}",
            caso["nombre"]
        );
    }
}

#[test]
fn tokens_primera_muestra_es_solo_linea_base() {
    let sal = ejecutar_op(&serde_json::json!({
        "op": "tokens-dif", "anterior": null,
        "totales": {"entrada": 1, "cache": 2, "salida": 3},
        "ts": 1700000000.0, "intervalo": 600.0,
        "ahora_iso": "2026-11-30T11:10:00-03:00",
    }))
    .expect("tokens-dif");
    assert_eq!(sal["escribir"], Value::Bool(false));
    assert_eq!(sal["hueco"], Value::Bool(false));
}

#[test]
fn tokens_ciego_repetido_no_escribe() {
    let sal = ejecutar_op(&serde_json::json!({
        "op": "tokens-dif",
        "anterior": {"ts": 1699999000.0, "totales": null},
        "totales": null,
        "ts": 1700000000.0, "intervalo": 600.0,
        "ahora_iso": "2026-11-30T11:10:00-03:00",
    }))
    .expect("tokens-dif");
    assert_eq!(sal["escribir"], Value::Bool(false));
}

#[test]
fn tokens_dif_negativa_se_anula() {
    let sal = ejecutar_op(&serde_json::json!({
        "op": "tokens-dif",
        "anterior": {"ts": 1699999000.0, "totales": {"entrada": 5, "cache": 5, "salida": 5}},
        "totales": {"entrada": 6, "cache": 1, "salida": 6},
        "ts": 1700000000.0, "intervalo": 600.0,
        "ahora_iso": "2026-11-30T11:10:00-03:00",
    }))
    .expect("tokens-dif");
    assert!(sal["dif"].is_null());
    assert_eq!(sal["escribir"], Value::Bool(true));
}

#[test]
fn op_desconocida_falla() {
    assert!(ejecutar_op(&serde_json::json!({"op": "nada"})).is_err());
    assert!(ejecutar_op(&serde_json::json!({})).is_err());
}
