//! The one lock seal: the `candados_ok` stamp on a
//! PR's receipts, with the head it covers and who sealed it. `aprobar` and
//! `away merge` (a person's `--candados-ok`) both write through here, so the merge reads one seal and never a second path.
//!
//! The seal is inherited over the same merged tree (PRECHEQUEO-UNICO,
//! point 2): [`relay_engine_base::firma_ops::candados_en`] reads it for a clean sync with
//! main exactly like the signature, so a sync keeps the authorization.

use relay_engine_base::firma_ops::candados_stamp;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::recibos;
use serde_json::{json, Map, Value};
use std::path::Path;

/// Stamps a `--borrado-ok` authorization on every receipt of `pr`: the
/// motive (the owner's words, or `ventana away`), the head it covers and
/// the deleted functions it covers (`ruta`/`nombre` each), with the
/// signer's session stamp when there is one.
///
/// # Errors
/// A receipt the writer refuses or cannot read.
pub fn sellar_borrado(
    root: &Path,
    pr: u64,
    sha: &str,
    motivo: &str,
    funciones: &[relay_gate::candados::FuncionBorrada],
    firma: Option<&Map<String, Value>>,
) -> Result<(), String> {
    let motivo = motivo.trim();
    if motivo.is_empty() {
        return Ok(());
    }
    for pedido in recibos::pedidos_de_pr(root, pr) {
        let datos = relay_engine_base::receipt_base::show(root, &pedido)
            .unwrap_or_else(|| Value::Object(Map::new()));
        let fijado = Some(sha)
            .filter(|s| !s.is_empty())
            .or_else(|| datos.get("pr_head").and_then(Value::as_str));
        let mut cambios = Map::new();
        cambios.insert("borrado_ok".to_string(), Value::String(motivo.to_string()));
        if let Some(head) = fijado {
            cambios.insert(
                "borrado_ok_head".to_string(),
                Value::String(head.to_string()),
            );
        }
        cambios.insert(
            "borrado_ok_funciones".to_string(),
            Value::Array(
                funciones
                    .iter()
                    .map(|f| json!({"ruta": f.ruta, "nombre": f.nombre}))
                    .collect(),
            ),
        );
        if let Some(firma) = firma {
            let sello = ["buzon", "harness", "sesion"]
                .iter()
                .filter_map(|clave| {
                    firma
                        .get(*clave)
                        .and_then(Value::as_str)
                        .map(|s| ((*clave).to_string(), Value::String(s.to_string())))
                })
                .collect::<Map<_, _>>();
            if !sello.is_empty() {
                cambios.insert("borrado_ok_firma".to_string(), Value::Object(sello));
            }
        }
        let cambio = Cambio {
            datos: cambios,
            ..Cambio::default()
        };
        recibo_escritor::actualizar(root, &pedido, &cambio, "aprobar")?;
    }
    Ok(())
}

/// Stamps `motivo` on every receipt of `pr`: the head it authorizes (`sha`,
/// or each receipt's own `pr_head` when `sha` is empty), the signer's session
/// stamp when there is one, and `por` (the mailbox that sealed) under `candados_ok_por`.
///
/// `origen` names the writer in the projection. A motive that trims to
/// nothing stamps nothing, like `candados_stamp`.
///
/// # Errors
/// A receipt the writer refuses or cannot read.
pub fn sellar(
    root: &Path,
    pr: u64,
    sha: &str,
    motivo: &str,
    firma: Option<&Map<String, Value>>,
    por: Option<&str>,
    origen: &str,
) -> Result<(), String> {
    for pedido in recibos::pedidos_de_pr(root, pr) {
        let datos = relay_engine_base::receipt_base::show(root, &pedido)
            .unwrap_or_else(|| Value::Object(Map::new()));
        let fijado = Some(sha)
            .filter(|s| !s.is_empty())
            .or_else(|| datos.get("pr_head").and_then(Value::as_str));
        let Some(mut cambios) = candados_stamp(motivo, fijado, firma) else {
            continue;
        };
        if let Some(por) = por.map(str::trim).filter(|p| !p.is_empty()) {
            cambios.insert(
                "candados_ok_por".to_string(),
                Value::String(por.to_string()),
            );
        }
        let cambio = Cambio {
            datos: cambios,
            ..Cambio::default()
        };
        recibo_escritor::actualizar(root, &pedido, &cambio, origen)?;
    }
    Ok(())
}
