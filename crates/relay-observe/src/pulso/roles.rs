//! Role session state over a drained sample (RUST-81).
//!
//! The bridge samples the registry, the harness ports and the already read
//! mailboxes once per refresh and passes the sample in `muestra`; this
//! module never touches the registry, the ports or the filesystem. A
//! missing or blind sample normalizes to [`vacio`], never to invented
//! states.
#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Fail-closed empty state: blind column, no sub-lines.
pub fn vacio() -> Value {
    json!({
        "po": {"buzon": "", "estado": "sin sesión", "linea": "", "min": null},
        "pms": [], "activos": 0, "registrados": 0, "po_vivo": false,
        "lanzables": false, "ciego": true, "alerta": false,
    })
}

fn es_fila_valida(fila: &Value) -> bool {
    fila.get("buzon").and_then(Value::as_str).is_some()
        && fila.get("estado").and_then(Value::as_str).is_some()
}

fn normaliza_fila(fila: &Value) -> Value {
    json!({
        "buzon": fila.get("buzon").and_then(Value::as_str).unwrap_or(""),
        "estado": fila.get("estado").and_then(Value::as_str).unwrap_or("sin sesión"),
        "linea": fila.get("linea").and_then(Value::as_str).unwrap_or(""),
        "min": fila.get("min").cloned().unwrap_or(Value::Null),
    })
}

/// Session state of the drained sample; blind or malformed means [`vacio`].
pub fn sesiones(muestra: &Value) -> Value {
    if muestra.is_null() {
        return vacio();
    }
    if muestra
        .get("ciego")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        return vacio();
    }
    let po = muestra.get("po").unwrap_or(&Value::Null);
    let pms = muestra
        .get("pms")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !es_fila_valida(po) {
        return vacio();
    }
    let filas: Vec<Value> = pms.iter().map(normaliza_fila).collect();
    let activos = filas
        .iter()
        .filter(|f| f.get("estado").and_then(Value::as_str) == Some("trabajando"))
        .count();
    let po_vivo = matches!(
        po.get("estado").and_then(Value::as_str),
        Some("trabajando" | "ocioso")
    );
    let lanzables = muestra
        .get("lanzables")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    json!({
        "po": normaliza_fila(po),
        "pms": filas,
        "activos": activos,
        "registrados": pms.len(),
        "po_vivo": po_vivo,
        "lanzables": lanzables,
        "ciego": false,
        "alerta": !po_vivo || (lanzables && activos == 0),
    })
}
