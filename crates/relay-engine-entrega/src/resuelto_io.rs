//! Disk/network side of live returns over delivery receipts.
//! `git` fails open to `None`, like Python.

use std::path::Path;

use serde_json::Value;

/// `(pid, receipt)` of every legible `.delivery`, live or archived.
///
/// FUENTE-UNICA-R3 item 10: the enumeration is the single relay-log reader
/// (`show_deliveries`: `.delivery` table rows unioned with the live and
/// archived files, deduplicated by id with the row winning). The old walk
/// listed a live+archived same-id pair twice.
pub fn recibos_de(root: &Path) -> Vec<(String, Value)> {
    let base = relay_engine_base::receipt_base::base(root);
    relay_log::show_deliveries(base.as_ref(), root)
}
