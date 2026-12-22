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
    let cfg = relay_engine_servicio::wakeup_config::leer_para(Some(base)).ok()?;
    let managed = relay_config::roles::es_pm(to, &cfg);
    send_con_clase(
        raiz,
        to,
        texto,
        if managed { "resultado" } else { "decision" },
    )
}

/// [`send`] with an explicit class. The PO-bound stuck-skill warning
/// (`[bloqueo] …`) must travel as `bloqueo`: the PO mailbox is a managed
/// mailbox, so the default above would label it `resultado` and the PO
/// filter would drop it without a row.
fn send_con_clase(raiz: &str, to: &str, texto: &str, clase: &str) -> Option<String> {
    let base = Path::new(raiz);
    let cfg = relay_engine_servicio::wakeup_config::leer_para(Some(base)).ok()?;
    let managed = relay_config::roles::es_pm(to, &cfg);
    let resolved = relay_core::inbox::resolve_inbox(base);
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: resolved.clone(),
        relay: relay_core::entorno::exe_actual(),
    };
    relay_avisos::envio::enviar(
        &resolved,
        &relay_avisos::envio::Envio {
            clase,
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
    // A refusal without a message has nothing to say to anyone.
    if mensaje.trim().is_empty() {
        return;
    }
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
    let po = relay_config::po_de_en(base);
    // `[bloqueo]` travels as the escalation class the PO mailbox admits,
    // and the sha is marked only once the warning actually landed: a
    // dropped notice must retry on the next pass, not stay silent. Some
    // warning texts arrive unlabeled («binario de la skill viejo: …»);
    // the mailbox only takes labeled rows, so the label goes here.
    let texto = if mensaje.starts_with('[') {
        mensaje.to_string()
    } else {
        format!("[bloqueo] {mensaje}")
    };
    let entregado = send_con_clase(&root, &po, &texto, "bloqueo").is_some();
    if entregado {
        if let Some(sha) = sha {
            mark_warned(&root, sha);
        }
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
        relay_avisos::envio::reemplazar(&resolved, buzon, &anterior.id, mid, &now);
    }
}

/// Managed mailboxes with activity: the skill notice audience.
fn notice_boxes(raiz: &str) -> Vec<String> {
    let base = Path::new(raiz);
    let Ok(cfg) = relay_engine_servicio::wakeup_config::leer_para(Some(base)) else {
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
            relay_engine_servicio::wakeup_config::gestionada(b, &cfg)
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
    let is_pm = relay_engine_servicio::wakeup_config::leer_para(Some(base))
        .map(|cfg| relay_config::roles::es_pm(buzon, &cfg))
        .unwrap_or(false);
    let base_real = relay_core::fs::canonical(base).unwrap_or_else(|_| base.to_path_buf());
    let gestion = relay_config::gestion_de(&base_real);
    let receipts = relay_log::receipts_at(base);
    for entry in relay_log::launches_at(&gestion.join("inbox")) {
        if is_pm && entry.get("pm").and_then(|p| p.as_str()) != Some(buzon) {
            continue;
        }
        let receipt = entry
            .get("id")
            .and_then(|id| id.as_str())
            .and_then(|id| receipts.get(id));
        if order_alive(&gestion, &entry, receipt) {
            return true;
        }
    }
    // Best-effort like Python: unreadable data is no activity.
    false
}

/// Whether the order session shows busy in the opencode store; `None` on an
/// unreadable store.
fn session_busy(session: &str) -> Option<bool> {
    let db = relay_harness::sesion::Opencode::ruta_del_entorno(&relay_core::entorno::Sistema)?;
    let conn = relay_harness::sesion::abrir_lectura(db).ok()?;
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

/// Whether a launch entry counts as live for the skill notice audience.
///
/// An unobservable order is no activity: the notice only goes to whoever
/// holds something live.
fn order_alive(
    root: &Path,
    entry: &serde_json::Value,
    receipt: Option<&serde_json::Value>,
) -> bool {
    let nulo = serde_json::Value::Null;
    let Ok(answer) =
        relay_engine_base::vida_lecturas::estado_pedido(root, entry, receipt.or(Some(&nulo)))
    else {
        return false;
    };
    if answer.desconocido {
        return false;
    }
    if !answer.harness {
        return matches!(answer.estado.as_str(), "lanzado" | "en_gate");
    }
    let session = relay_core::json::texto(entry, "session");
    if session.is_empty() {
        return false;
    }
    session_busy(session).is_some_and(|running| running)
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
    // AVISOS-SOLO-ACCION: «skill actualizada» is a fact for the PO
    // mailbox (the new sha stands in the dist record); only working
    // mailboxes are told to re-read SKILL.md.
    let po = relay_config::po_de_en(Path::new(&root));
    for to in notice_boxes(&root) {
        if to == po {
            continue;
        }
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

    /// AVISOS-SOLO-ACCION (round 1): the `[bloqueo]` stuck-skill warning
    /// goes to the PO mailbox as the escalation class, lands as a row
    /// there, and only then is the sha marked as warned.
    #[test]
    fn warn_blocked_lands_in_the_po_box_as_bloqueo() {
        std::env::set_var("AGENT_RELAY_TEST_REPO", "1");
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).unwrap();
        let root = inbox.to_string_lossy().into_owned();
        warn_blocked(
            Some(&root),
            "[bloqueo] skill atrasada en 3 commits y no se puede avanzar: prueba",
            Some("abc123"),
        );
        let po = std::fs::read_to_string(inbox.join("PO.md")).unwrap_or_default();
        assert!(po.contains("[bloqueo] skill atrasada"), "{po}");
        assert!(po.contains("{clase:bloqueo}"), "{po}");
        assert!(already_warned(&root, "abc123"), "marked once delivered");
        // An unlabeled warning text gains the `[bloqueo]` label here (the
        // mailbox refuses unlabeled rows) and lands the same way.
        warn_blocked(
            Some(&root),
            "binario de la skill viejo: cargo falló",
            Some("def456"),
        );
        let po = std::fs::read_to_string(inbox.join("PO.md")).unwrap_or_default();
        assert!(po.contains("[bloqueo] binario de la skill viejo"), "{po}");
        assert!(already_warned(&root, "def456"), "marked once delivered");
    }
}
