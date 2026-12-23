use std::path::Path;

/// Mail sender.
const SENDER: &str = "relay";

/// PO warning mark: one notice per sha.
const BLOCK_MARK: &str = ".skill-al-dia-bloqueo";

/// Mailbox notice through the native writer; returns the message id. The
/// stuck-skill warning (`[bloqueo] …`) travels as `bloqueo`: the
/// supervisor's mailbox drops a `resultado` without a row.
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

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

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
