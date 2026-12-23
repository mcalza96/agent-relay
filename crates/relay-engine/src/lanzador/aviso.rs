//! The launcher's notice to the supervisor. A blocked request is a task for the
//! technical role with the relaunch and discard commands; anything else
//! (an uncertain start) is a result notice to the request's owner.

use relay_core::json::texto as campo;
use relay_gate::runner::citar;
use serde_json::Value;
use std::path::Path;

fn cita(args: &[&str]) -> String {
    let mut t = "relay".to_string();
    for a in args {
        t.push(' ');
        t.push_str(&citar(a));
    }
    t
}

/// The relaunch and discard commands of a refused request. Both need a
/// closed cause (RELANZAR-MOTIVO): the reader picks one from the list, so
/// the commands show the choice instead of the free-text error.
fn comandos(root: &Path, entry: &Value) -> (String, String) {
    let ticket = campo(entry, "ticket");
    let r = root.to_string_lossy();
    let prompt = Some(campo(entry, "prompt"))
        .filter(|p| !p.is_empty())
        .unwrap_or("<prompt>");
    let causas = relay_log::revision_choice_syntax();
    let relanzar = cita(&[
        "inbox", "lanzar", &r, "--ticket", ticket, "--prompt", prompt, "--retry", "--causa",
        &causas,
    ]);
    let descartar = cita(&[
        "dev_worktree",
        "descartar",
        &r,
        "--pedido",
        campo(entry, "id"),
        "--causa",
        &causas,
    ]);
    (relanzar, descartar)
}

/// How a refused request is unblocked: fix it and relaunch, or discard it.
/// The one wording the notice and the readers (`estado`, `panel`) share.
#[must_use]
pub fn arreglo(root: &Path, entry: &Value) -> String {
    let (relanzar, descartar) = comandos(root, entry);
    format!("corrige y relanza con {relanzar}, o descarta con {descartar}")
}

/// `(class, text)` of the notice for `entry` and `msg`.
#[must_use]
pub fn texto(root: &Path, entry: &Value, msg: &str) -> (&'static str, String) {
    let ticket = campo(entry, "ticket");
    if campo(entry, "status") != "blocked" {
        return ("bloqueo", format!("[bloqueo] {ticket}: {msg}"));
    }
    let (relanzar, descartar) = comandos(root, entry);
    (
        // An `[encargo]` with the relaunch/discard commands: a decision
        // for the owning mailbox, the class the PO mailbox admits.
        "decision",
        format!(
            "[encargo] {ticket}: {msg} Corrige y relanza con {relanzar}, o descarta con {descartar}; \
             revisa cualquier worktree conservado."
        ),
    )
}

/// Sends the notice; a send failure never stops the launcher.
pub fn avisar(root: &Path, relay: Option<&Path>, entry: &Value, msg: &str) {
    let (clase, texto) = texto(root, entry, msg);
    let envio = relay_avisos::envio::Envio {
        clase,
        remitente: "lanzador",
        texto: &texto,
        ticket: Some(campo(entry, "ticket")).filter(|t| !t.is_empty()),
        pm: Some(campo(entry, "pm")).filter(|p| !p.is_empty()),
        ..relay_avisos::envio::Envio::default()
    };
    let entorno = crate::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: relay.map(Path::to_path_buf),
    };
    let _ = relay_avisos::envio::enviar(root, &envio, &entorno);
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// The launcher is native: its notices name `relay`.
    #[test]
    fn blocked_notice_names_the_native_binary() {
        let entry = serde_json::json!({"ticket": "T", "pm": "PM-a", "status": "blocked",
                                       "id": "T--PM-a--1", "error": "boom"});
        let (clase, texto) = texto(Path::new("/g/inbox"), &entry, "boom");
        assert_eq!(clase, "decision");
        assert!(texto.contains("relanza con relay inbox lanzar"), "{texto}");
        assert!(
            texto.contains("descarta con relay dev_worktree descartar"),
            "{texto}"
        );
        assert!(!texto.contains("python"), "{texto}");
    }
}
