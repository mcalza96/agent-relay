//! Disk side of resolved-reference evidence: delivery receipts and the
//! live returns on a sha (`devoluciones`).

use std::path::Path;

use serde_json::Value;

/// `(pid, receipt)` of every legible `.delivery`, live or archived.
///
/// FUENTE-UNICA-R3 item 10: the enumeration is the single relay-log reader
/// (`show_deliveries`: `.delivery` table rows unioned with the live and
/// archived files, deduplicated by id with the row winning). The old walk
/// listed a live+archived same-id pair twice; `devoluciones` (a per-id
/// lookup) sees the same id set with each id once.
pub fn recibos_de(root: &Path) -> Vec<(String, Value)> {
    let base = crate::receipt_base::base(root);
    relay_log::show_deliveries(base.as_ref(), root)
}

/// Live returns on this sha: `(pid, pm, true)` with a recent wake.
pub fn devoluciones(root: &Path, sha: &str, ahora_epoch: f64) -> Vec<(String, String, bool)> {
    if sha.is_empty() {
        return Vec::new();
    }
    let vivo_min = crate::avisos_real::config_de(root).topes.pm_vivo_min;
    let wakes = std::fs::read(root.join(".wakes.log")).unwrap_or_default();
    let cola = crate::despertar_log::cola_log(&wakes);
    let mut salida = Vec::new();
    for (pid, datos) in recibos_de(root) {
        let toca = datos.get("pr_head").and_then(|v| v.as_str()) == Some(sha)
            || datos.get("commit").and_then(|v| v.as_str()) == Some(sha);
        if !toca || !devuelve(&datos) {
            continue;
        }
        let Some(pm) = datos.get("pm").and_then(Value::as_str) else {
            continue;
        };
        let reciente = crate::despertar_log::ultimo_despertar(cola, pm)
            .is_some_and(|ultimo| ahora_epoch - ultimo < vivo_min * 60.0);
        if reciente {
            salida.push((pid, pm.to_string(), true));
        }
    }
    salida
}

/// `deriva_returned(recibo, False)`.
fn devuelve(datos: &Value) -> bool {
    use relay_request::revisar::{deriva_returned, Recibo, Revision};
    let revision = datos.get("revision").and_then(|r| {
        r.as_object().map(|rev| Revision {
            veredicto: rev
                .get("veredicto")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            commit: rev
                .get("commit")
                .and_then(Value::as_str)
                .map(str::to_string),
            motivo: rev
                .get("motivo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    });
    deriva_returned(&Recibo {
        id: datos
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        commit: datos
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string),
        revision,
    })
}
