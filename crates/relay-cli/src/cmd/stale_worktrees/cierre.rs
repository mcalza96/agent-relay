use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_git::worktree::{self};
use relay_git::GitCli;

use super::barrido::{dirty, scratch_index};
use super::ordenes::{illegible, launch_records, order_terminal};
use super::REMOTE;

/// Final receipts: a terminal order with no launch entry still ends here.
const FINAL_STATES: &[&str] = &["closed", "discarded", "superseded", "dropped"];

/// Sweep line for a dev worktree: the engine decides, `dev_worktree` acts.
///
/// Returns `None` when the plain classify/age path below must run instead
/// (terminal order without a receipt, a discard/remove still too young, or
/// a dry discard/remove): the Python fall-through, kept so a dry run still
/// shows `would remove`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sweep_close(
    repo: &str,
    meta: &serde_json::Value,
    path: &Path,
    dry: bool,
    busy: &BTreeSet<PathBuf>,
    older: f64,
    now: f64,
) -> Option<String> {
    let id = relay_core::json::texto(meta, "id");
    let root = meta
        .get("gestion")
        .and_then(serde_json::Value::as_str)
        .filter(|g| !g.is_empty())
        .map(|g| Path::new(g).join("inbox"))
        .unwrap_or_default();
    let data: BTreeMap<String, serde_json::Value> = if root.as_os_str().is_empty() {
        BTreeMap::new()
    } else {
        relay_log::receipts_at(&root)
    };
    let receipt = data.get(id);
    let entry = if root.as_os_str().is_empty() {
        None
    } else {
        launch_records(&root)
            .into_iter()
            .find(|e| relay_core::json::texto(e, "id") == id)
    };
    let mut terminal = match &entry {
        Some(e) => order_terminal(&root, e, receipt),
        None => false,
    };
    if receipt.is_none() && !root.as_os_str().is_empty() && !illegible(&root).contains(id) {
        if terminal {
            return None;
        }
        return Some(format!(
            "kept {}: entrega aislada pendiente de cierre verificado",
            path.display()
        ));
    }
    let estado = receipt
        .and_then(|r| r.get("status"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("sin_recibo");
    let commit = receipt.map_or("", |r| relay_core::json::texto(r, "commit"));
    if entry.is_none() && FINAL_STATES.contains(&relay_log::consultas::normalizar(estado)) {
        terminal = true;
    }
    let real_path = relay_core::fs::canonical(path).unwrap_or_else(|_| path.to_path_buf());
    if busy.iter().any(|d| {
        let r = relay_core::fs::canonical(d).unwrap_or_else(|_| d.to_path_buf());
        r == real_path || r.starts_with(real_path.join(""))
    }) {
        return Some(format!("kept {}: in use", path.display()));
    }
    let integrated = !commit.is_empty()
        && estado == "delivered"
        && terminal
        && relay_git::ancestro(&GitCli, Path::new(repo), commit, REMOTE).unwrap_or(false);
    // Same table as the `worktree.barrido` engine op: close an integrated
    // delivery, discard a superseded one, remove a closed throwaway.
    let action = if !terminal {
        "keep"
    } else if estado == "delivered" && integrated {
        "close"
    } else if estado == "superseded" {
        "discard"
    } else if matches!(estado, "closed" | "descartado" | "dropped") {
        "remove"
    } else {
        "keep"
    };
    if dry && action != "keep" {
        return Some(format!(
            "would {action} {}: {estado} receipt",
            path.display()
        ));
    }
    if action == "close" {
        return match relay_engine_motor::cierre::cerrar(&root, id, commit, false) {
            Ok(_) => Some(format!(
                "closed {}: delivered worktree integrated in origin/main",
                path.display()
            )),
            Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
        };
    }
    let retire = action == "discard" || action == "remove" || (estado == "sin_entrega" && terminal);
    if !retire {
        return Some(format!(
            "kept {}: entrega {estado} sin integrar",
            path.display()
        ));
    }
    if (now - worktree::last_activity(&GitCli, path)) / 3600.0 < older {
        return None;
    }
    let saved = if dirty(path) {
        match scratch_index().and_then(|index| {
            worktree::conserve(&GitCli, Path::new(repo), path, &index).map_err(|e| e.to_string())
        }) {
            Ok(c) => format!(" saved as {} {}", c.branch, c.short),
            Err(e) => return Some(format!("FAILED {}: {e}", path.display())),
        }
    } else {
        String::new()
    };
    if action == "discard" && receipt.is_some_and(|r| r.get("commit").is_some()) {
        // No PM decision behind a sweep: the cause comes from the recorded
        // event (the stored discard cause), never typed by hand.
        return match crate::dev_worktree_descartar::descartar_con(&root, id, None, false, &GitCli) {
            Ok(_) => Some(format!(
                "discarded {}: superseded delivery{saved}",
                path.display()
            )),
            Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
        };
    }
    match crate::dev_worktree_retirar_ticket::retirar_dir(&root, path, &GitCli) {
        Ok(_) => {
            let kind = if saved.is_empty() {
                "removable"
            } else {
                "dirty"
            };
            Some(format!(
                "removed {} ({kind}){saved}; rama y candado retirados",
                path.display()
            ))
        }
        Err(e) => Some(format!("kept {}: closure pending: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_orders_end() {
        assert!(FINAL_STATES.contains(&"closed"));
        assert!(!FINAL_STATES.contains(&"delivered"));
    }
}
