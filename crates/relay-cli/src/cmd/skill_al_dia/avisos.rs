use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::puerta::git;

/// Mail sender (`skill_sync.REMITENTE`).
const SENDER: &str = "relay";

/// PO warning mark: one notice per sha.
const BLOCK_MARK: &str = ".skill-al-dia-bloqueo";

/// Mailbox notice through the native writer; returns the message id.
fn send(raiz: &str, to: &str, texto: &str) -> Option<String> {
    let base = Path::new(raiz);
    let cfg = relay_engine::wakeup_config::leer_para(Some(base)).ok()?;
    let managed = relay_engine::wakeup_config::es_pm(to, &cfg);
    let resolved = relay_core::inbox::resolve_inbox(base);
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: resolved.clone(),
        relay: std::env::current_exe().ok(),
    };
    relay_avisos::envio::enviar(
        &resolved,
        &relay_avisos::envio::Envio {
            clase: if managed { "resultado" } else { "decision" },
            remitente: SENDER,
            texto,
            ticket: None,
            pr: None,
            pm: managed.then_some(to),
            objeto: None,
            head: None,
            hecho: None,
        },
        &entorno,
    )
    .ok()
    .flatten()
}

/// Warn the PO once per sha (no noisy retry on every pass).
pub(crate) fn warn_blocked(raiz: Option<&str>, mensaje: &str, sha: Option<&str>) {
    let Some(root) = raiz
        .map(str::to_string)
        .or_else(|| {
            let inbox = relay_config::inbox_de(&std::env::current_dir().ok()?);
            inbox.is_dir().then(|| inbox.to_string_lossy().into_owned())
        })
        .filter(|r| !r.is_empty())
    else {
        return;
    };
    if let Some(sha) = sha {
        if already_warned(&root, sha) {
            return;
        }
    }
    let base = Path::new(&root);
    let po =
        relay_engine::avisos_real::buzon_de_rol(base, "po").unwrap_or_else(|| "PO".to_string());
    let _ = send(&root, &po, mensaje);
    if let Some(sha) = sha {
        mark_warned(&root, sha);
    }
}

fn already_warned(raiz: &str, sha: &str) -> bool {
    std::fs::read_to_string(Path::new(raiz).join(BLOCK_MARK))
        .map(|s| s.trim() == sha)
        .unwrap_or(false)
}

fn mark_warned(raiz: &str, sha: &str) {
    let _ = std::fs::write(Path::new(raiz).join(BLOCK_MARK), sha);
}

/// Previous unread skill notices stand replaced, one mailbox at a time.
fn replace_previous(raiz: &str, buzon: &str, mid: Option<&str>) {
    let Some(mid) = mid else {
        return;
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(raiz));
    let Ok(mailbox) = relay_notify::mailbox::Mailbox::new(&resolved, buzon) else {
        return;
    };
    let Ok(messages) = mailbox.messages() else {
        return;
    };
    let now = crate::salida::ahora_sello();
    for anterior in messages
        .iter()
        .filter(|m| m.unread() && m.id != mid && m.text.starts_with("[aviso] skill actualizada"))
    {
        let mut map = serde_json::Map::new();
        map.insert(
            "buzon".to_string(),
            serde_json::Value::String(buzon.to_string()),
        );
        map.insert(
            "mid".to_string(),
            serde_json::Value::String(anterior.id.clone()),
        );
        relay_avisos::envio::reemplazar(&resolved, &map, mid, &now);
    }
}

/// Managed mailboxes with activity: the skill notice audience.
fn notice_boxes(raiz: &str) -> Vec<String> {
    let base = Path::new(raiz);
    let Ok(cfg) = relay_engine::wakeup_config::leer_para(Some(base)) else {
        return Vec::new();
    };
    let registry: Vec<String> = relay_harness::sesiones::load(base)
        .unwrap_or_default()
        .keys()
        .cloned()
        .collect();
    relay_notify::mailbox::mailboxes(base)
        .unwrap_or_default()
        .into_iter()
        .filter(|b| {
            relay_engine::wakeup_config::gestionada(b, &cfg)
                && registry.iter().any(|r| r == b)
                && has_activity(raiz, b)
        })
        .collect()
}

/// A live order or own message in the last 24 h (WAKE-AGRUPADO).
fn has_activity(raiz: &str, buzon: &str) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let cutoff = now - 86400.0;
    let resolved = relay_core::inbox::resolve_inbox(Path::new(raiz));
    if let Ok(mailbox) = relay_notify::mailbox::Mailbox::new(&resolved, buzon) {
        if let Ok(messages) = mailbox.messages() {
            for m in messages {
                if epoch_of(&m.sent) >= cutoff {
                    return true;
                }
            }
        }
    }
    // A live launch record counts too (`vivo_para(..., cupo=False)`): a PM
    // mailbox only looks at its own orders.
    let base = Path::new(raiz);
    let is_pm = relay_engine::wakeup_config::leer_para(Some(base))
        .map(|cfg| relay_engine::wakeup_config::es_pm(buzon, &cfg))
        .unwrap_or(false);
    let base_real = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let gestion = relay_config::gestion_de(&base_real);
    let receipts = relay_request::recibos::leer_recibos(base);
    for entry in crate::stale_worktrees::launch_records(base) {
        if is_pm && entry.get("pm").and_then(|p| p.as_str()) != Some(buzon) {
            continue;
        }
        let receipt = entry
            .get("id")
            .and_then(|id| id.as_str())
            .and_then(|id| receipts.get(id));
        if crate::stale_worktrees::order_alive(&gestion, &entry, receipt) {
            return true;
        }
    }
    // Best-effort like Python: unreadable data is no activity.
    false
}

/// Epoch seconds of a mailbox timestamp (`%Y-%m-%dT%H:%M:%S` mostly).
fn epoch_of(sent: &str) -> f64 {
    let digits: String = sent.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 14 {
        let y = digits[0..4].parse::<i64>().unwrap_or(1970);
        let mo = digits[4..6].parse::<i64>().unwrap_or(1);
        let d = digits[6..8].parse::<i64>().unwrap_or(1);
        let h = digits[8..10].parse::<i64>().unwrap_or(0);
        let mi = digits[10..12].parse::<i64>().unwrap_or(0);
        let s = digits[12..14].parse::<i64>().unwrap_or(0);
        // Days since epoch via the single civil-date owner.
        let days = relay_core::entorno::dias_desde_civil(y, mo, d);
        return (days * 86400 + h * 3600 + mi * 60 + s) as f64;
    }
    0.0
}

/// Tell every managed active session the skill moved.
pub(crate) fn announce_updated(raiz: Option<&str>, skill: &str, viejo: &str, nuevo: &str) {
    let Some(root) = raiz.map(str::to_string).or_else(|| {
        let inbox = relay_config::inbox_de(&std::env::current_dir().ok()?);
        inbox.is_dir().then(|| inbox.to_string_lossy().into_owned())
    }) else {
        return;
    };
    let diff = match git(skill, &["diff", "--name-only", viejo, nuevo]) {
        Ok(d) => d,
        Err(_) => return,
    };
    let mds: Vec<String> =
        relay_dist::skill::atender(&serde_json::json!({"op": "skill.mds", "diff": diff}))
            .ok()
            .and_then(|r| r.get("mds").cloned())
            .and_then(|m| {
                m.as_array().map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default();
    if mds.is_empty() {
        return;
    }
    let texto = relay_dist::skill::atender(&serde_json::json!({
        "op": "skill.texto", "sha": nuevo, "mds": mds,
    }))
    .ok()
    .and_then(|r| r.get("texto").and_then(|t| t.as_str()).map(str::to_string))
    .unwrap_or_default();
    if texto.is_empty() {
        return;
    }
    for to in notice_boxes(&root) {
        if let Some(mid) = send(&root, &to, &texto) {
            replace_previous(&root, &to, Some(&mid));
        }
    }
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn epoch_of_parses_mailbox_stamps() {
        assert!(epoch_of("2026-01-01T00:00:00") >= 1767225600.0);
        assert_eq!(epoch_of(""), 0.0);
        assert_eq!(epoch_of("unread"), 0.0);
    }
}
