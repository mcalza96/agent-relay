use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `<gestion>/inbox` maps to `<gestion>`; any other root maps to itself.
pub(crate) fn gestion_of(root: &Path) -> PathBuf {
    let abs = real(root);
    if abs.file_name().is_some_and(|n| n == "inbox") {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    }
}

/// Launch-log entries (`<gestion>/inbox/.lanzar/log`, one JSON object per
/// line; a broken line is skipped, like the Python reader).
pub(crate) fn launch_records(root: &Path) -> Vec<serde_json::Value> {
    let path = gestion_of(root).join("inbox/.lanzar/log");
    std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter(serde_json::Value::is_object)
        .collect()
}

/// Receipts by order id (`root/.lanzar/*.delivery`, live or archived).
pub(crate) fn receipts(root: &Path) -> BTreeMap<String, serde_json::Value> {
    relay_engine::resuelto_io::recibos_de(root)
        .into_iter()
        .collect()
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

/// Whether the order session shows busy in the opencode store.
///
/// `None` on an unreadable store: unknown, never a removal reason.
pub(crate) fn session_busy(session: &str) -> Option<bool> {
    let db = std::env::var("OPENCODE_DB").unwrap_or_else(|_| {
        let home = relay_core::entorno::casa().unwrap_or_default();
        format!("{}/.local/share/opencode/opencode.db", home.display())
    });
    let conn = rusqlite::Connection::open_with_flags(
        Path::new(&db),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    conn.query_row(
        "select time_busy, time_idle from session_v2 where id = ?1",
        [session],
        |row| {
            let busy: i64 = row.get(0).unwrap_or(0);
            let idle: i64 = row.get(1).unwrap_or(0);
            Ok(busy > idle)
        },
    )
    .ok()
}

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
