//! The one lock seal (CANDADOS-POR-LENTE): the `candados_ok` stamp on a
//! PR's receipts, with the head it covers and who sealed it. `aprobar` (a
//! person's `--candados-ok`) and the reviewers' decision both write through
//! here, so the merge reads one seal and never a second path.
//!
//! The seal is inherited over the same merged tree (PRECHEQUEO-UNICO,
//! point 2): [`relay_engine_base::firma_ops::candados_en`] reads it for a clean sync with
//! main exactly like the signature, so a sync keeps the authorization.

use relay_engine_base::firma_ops::candados_stamp;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::recibos;
use serde_json::{Map, Value};
use std::path::Path;

/// The `candados_ok_por` value the reviewers' seal carries.
pub const POR_REVISORES: &str = "reviewers";

/// Stamps `motivo` on every receipt of `pr`: the head it authorizes (`sha`,
/// or each receipt's own `pr_head` when `sha` is empty), the signer's session
/// stamp when there is one, and `por` (who sealed: a mailbox role, or
/// [`POR_REVISORES`]) under `candados_ok_por`.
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
