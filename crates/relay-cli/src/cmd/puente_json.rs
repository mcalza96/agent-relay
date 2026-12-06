//! Shared JSON plumbing of the `--payload-json` bridge commands.
//!
//! Business rejections come back as data (`ok: false`), so the Python bridge
//! raises the exact recipe; process failure (exit 1) is only for a malformed
//! payload.
#![forbid(unsafe_code)]

use relay_board::status;
use serde_json::{json, Value};

pub(crate) fn uso() -> i32 {
    eprintln!("uso: relay status --payload-json {{\"op\":OP, ...}}");
    2
}

pub(crate) fn responder(valor: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&valor).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

pub(crate) fn rechazo(motivo: String) -> i32 {
    responder(json!({"ok": false, "rechazo": motivo}))
}

pub(crate) fn cambio() -> i32 {
    responder(json!({"ok": false, "cambio": true}))
}

pub(crate) fn error_status(e: status::Error) -> i32 {
    match e {
        status::Error::Rechazo(motivo) => rechazo(motivo),
        status::Error::Cambio => cambio(),
    }
}

pub(crate) fn cadena(payload: &Value, clave: &str) -> String {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub(crate) fn opt_cadena(payload: &Value, clave: &str) -> Option<String> {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub(crate) fn lista_cadenas(valor: Option<&Value>) -> Vec<String> {
    valor
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
