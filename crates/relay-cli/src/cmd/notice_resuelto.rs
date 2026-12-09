//! `resuelto.*` with disk and network: the fetch half of `messaging.resuelto`.
//!
//! Pure shapes stay in `relay_avisos::resuelto`; `gh`, `git`, the `STATUS.md`
//! scan and the in-progress gathering live here, failing open to `None`
//! like Python. No new bridge ops: the existing ones learn `root`.

use relay_avisos::resuelto;
use serde_json::{json, Value};

fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

/// Memo wire format: `{"repo#num": estado}`.
fn memo_de(payload: &Value) -> std::collections::HashMap<(String, u64), String> {
    let mut memo = std::collections::HashMap::new();
    if let Some(mapa) = payload.get("memo").and_then(Value::as_object) {
        for (clave, estado) in mapa {
            let (repo, num) = clave.rsplit_once('#').unwrap_or((clave.as_str(), ""));
            if let (Some(estado), Ok(num)) = (estado.as_str(), num.parse::<u64>()) {
                memo.insert((repo.to_string(), num), estado.to_string());
            }
        }
    }
    memo
}

fn memo_a(memo: &std::collections::HashMap<(String, u64), String>) -> Value {
    let mut mapa = serde_json::Map::new();
    for ((repo, num), estado) in memo {
        mapa.insert(format!("{repo}#{num}"), Value::String(estado.clone()));
    }
    Value::Object(mapa)
}

/// `resuelto.evidencia_pr`: pure with `estado`, fetching with `root`.
pub fn evidencia_pr(payload: &Value) -> Value {
    let repo = texto(payload.get("repo")).unwrap_or_default();
    let num = payload.get("num").and_then(Value::as_u64).unwrap_or(0);
    let sha = texto(payload.get("sha"));
    if payload.get("root").and_then(Value::as_str).is_none() {
        let estado = texto(payload.get("estado")).unwrap_or_default();
        return json!({"evidencia": resuelto::evidencia_pr(&repo, num, sha.as_deref(), &estado)
            .map(|e| e.0)});
    }
    let root = std::path::Path::new(payload.get("root").and_then(Value::as_str).unwrap_or(""));
    let red = payload.get("red").and_then(Value::as_bool).unwrap_or(true);
    let mut memo = memo_de(payload);
    let evidencia =
        relay_engine::resuelto_io::evidencia_pr(&repo, num, sha.as_deref(), root, red, &mut memo)
            .map(|e| e.0);
    json!({"evidencia": evidencia, "memo": memo_a(&memo)})
}

/// `resuelto.evidencia_ticket`: pure with `estado`, scanning with `root`.
pub fn evidencia_ticket(payload: &Value) -> Value {
    let ticket = texto(payload.get("ticket")).unwrap_or_default();
    if let Some(root) = payload.get("root").and_then(Value::as_str) {
        let root = std::path::Path::new(root);
        return json!({"evidencia": relay_engine::resuelto_io::evidencia_ticket(&ticket, root)
            .map(|e| e.0)});
    }
    let estado = texto(payload.get("estado")).unwrap_or_default();
    json!({"evidencia": resuelto::evidencia_ticket(&ticket, &estado).map(|e| e.0)})
}

/// `resuelto.hecho_curso`: gathers with `root`+`desde`, else the given lists.
pub fn hecho_curso(payload: &Value, referencia: Option<&resuelto::Referencia>) -> Value {
    if let (Some(root), Some(desde)) = (
        payload.get("root").and_then(Value::as_str),
        payload.get("desde").and_then(Value::as_f64),
    ) {
        let root = std::path::Path::new(root);
        let ahora = payload
            .get("ahora")
            .and_then(Value::as_f64)
            .unwrap_or_else(epoch_ahora);
        let clave = resuelto::clave_en_curso(referencia);
        let posteriores = relay_engine::resuelto_io::posteriores(root, desde);
        let (mids, devoluciones) = match clave {
            Some(ref clave) => (
                relay_engine::resuelto_io::mids_en_curso(root, clave),
                relay_engine::resuelto_io::devoluciones(
                    root,
                    &clave.sha.clone().unwrap_or_default(),
                    ahora,
                ),
            ),
            None => (Vec::new(), Vec::new()),
        };
        return json!({"evidencia": resuelto::hecho_en_curso(
            referencia, &posteriores, &mids, &devoluciones,
        ).map(|e| e.0)});
    }
    let posteriores: Vec<(String, String, String)> =
        serde_json::from_value(payload.get("posteriores").cloned().unwrap_or(Value::Null))
            .unwrap_or_default();
    let mids: Vec<(String, String)> =
        serde_json::from_value(payload.get("mids").cloned().unwrap_or(Value::Null))
            .unwrap_or_default();
    let devoluciones: Vec<(String, String, bool)> =
        serde_json::from_value(payload.get("devoluciones").cloned().unwrap_or(Value::Null))
            .unwrap_or_default();
    json!({"evidencia": resuelto::hecho_en_curso(
        referencia, &posteriores, &mids, &devoluciones,
    ).map(|e| e.0)})
}

/// Current time, epoch seconds.
fn epoch_ahora() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
