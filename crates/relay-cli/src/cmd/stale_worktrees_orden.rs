//! Terminal-order readers of the stale sweep (PY-CUT-SWEEP-R3, tope 400/archivo).
//!
//! Partido de `stale_worktrees_cierre.rs`: terminalidad por lector de vida
//! mas reserva fail-keep por sesion.

use std::collections::BTreeSet;
use std::path::Path;

use crate::stale_worktrees::session_busy;

/// Terminality of a launch entry, mirroring `records.estado_pedido`.
///
/// The native order-life reader decides; only the harness branch stays
/// with the caller, resolved here by the opencode store with the same
/// fail-closed rule (an unobservable session keeps the worktree).
pub(crate) fn order_terminal(
    root: &Path,
    entry: &serde_json::Value,
    receipt: Option<&serde_json::Value>,
) -> bool {
    let payload = serde_json::json!({
        "root": root.to_string_lossy(),
        "entry": entry,
        "recibo": receipt.cloned().unwrap_or(serde_json::Value::Null),
    });
    let Ok(answer) = relay_engine::vida_lecturas::atender_estado(&payload) else {
        return false;
    };
    if answer
        .get("desconocido")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return false;
    }
    if !answer
        .get("harness")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        // Same split as `records.vivo`: only a live order keeps the worktree.
        return !matches!(text(answer.get("estado")), "lanzado" | "en_gate");
    }
    let session = text(entry.get("session"));
    if session.is_empty() {
        return true;
    }
    // Unreadable store means unknown, and unknown keeps the worktree.
    match session_busy(session) {
        Some(running) => !running,
        None => false,
    }
}

/// Whether a launch entry counts as live for the skill notice audience,
/// mirroring `vivo_para(estado_pedido(...), cupo=False)`.
///
/// Same reader as [`order_terminal`] with the opposite unknown polarity:
/// an unobservable order is no activity (the notice only goes to whoever
/// holds something live), while the sweep keeps the worktree.
pub(crate) fn order_alive(
    root: &Path,
    entry: &serde_json::Value,
    receipt: Option<&serde_json::Value>,
) -> bool {
    let payload = serde_json::json!({
        "root": root.to_string_lossy(),
        "entry": entry,
        "recibo": receipt.cloned().unwrap_or(serde_json::Value::Null),
    });
    let Ok(answer) = relay_engine::vida_lecturas::atender_estado(&payload) else {
        return false;
    };
    if answer
        .get("desconocido")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return false;
    }
    if !answer
        .get("harness")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return matches!(text(answer.get("estado")), "lanzado" | "en_gate");
    }
    let session = text(entry.get("session"));
    if session.is_empty() {
        return false;
    }
    session_busy(session).is_some_and(|running| running)
}

/// Ids whose `.delivery` exists but does not parse.
pub(crate) fn illegible(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for dir in [root.join(".lanzar"), root.join(".lanzar/archivo")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("delivery") {
                continue;
            }
            let ok = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some();
            if !ok {
                out.insert(
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string(),
                );
            }
        }
    }
    out
}

pub(crate) fn text(value: Option<&serde_json::Value>) -> &str {
    value.and_then(serde_json::Value::as_str).unwrap_or("")
}
