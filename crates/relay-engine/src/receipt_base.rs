//! Shared receipt reads for the engine (FUENTE-UNICA-R3): the event base
//! when the inbox has one (readers never create it), and the single
//! table-first receipt document through `relay_log::mostrar_recibos`.
//! Every engine reader that needs one receipt goes through here so no
//! module builds a `.lanzar/<id>.delivery` path or opens the base its own
//! way.

use std::path::Path;

use serde_json::Value;

/// The event base of `root` when its DB file already exists; `None` for a
/// fresh inbox (no file or no mailbox root), never creating anything.
pub(crate) fn base(root: &Path) -> Option<rusqlite::Connection> {
    relay_log::connect_if_present(&relay_log::ruta_db(root))
}

/// The receipt document of `id`: the table row first, the live then the
/// archived file only for gap ids (inside `relay-log`). `None` when the id
/// is not a pedido id or no source holds it.
pub(crate) fn show(root: &Path, id: &str) -> Option<Value> {
    let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
    let base = base(root);
    let docs = relay_log::mostrar_recibos(base.as_ref(), root, &[pid]).ok()?;
    docs.get(id).cloned().flatten()
}
