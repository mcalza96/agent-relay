//! TRAZA-AVISO: `relay inbox traza <root> <mailbox> <M-NNN>` and the
//! `aviso.visto` fact a mailbox read records.
//!
//! A native `inbox read` of unread rows is what the addressee's session runs
//! to see its messages (the Claude plugin before submitting the turn, a PM
//! when the wake tells it to). Each unread id it lists gets one
//! `aviso.visto` fact with the reading session as actor, so the trace proves
//! the message reached the addressee instead of trusting the sender.

use relay_core::entorno::{Entorno, Sistema};
use relay_notify::mailbox::Mailbox;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The reading session: the first adapter session variable set, else the
/// declared mailbox (`AGENT_RELAY_BUZON`), else `unknown`.
fn lector() -> String {
    let s = Sistema;
    let skill: Option<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent().map(Path::to_path_buf));
    let desde_adapter = skill.and_then(|k| {
        relay_engine::firmante::adapters(&relay_engine::firmante::dir_adapters(&k))
            .iter()
            .find_map(|a| {
                let v = a.variables_sesion.first()?;
                let sid = s.var(v)?.trim().to_string();
                (!sid.is_empty()).then(|| format!("{}:{sid}", a.nombre))
            })
    });
    desde_adapter
        .or_else(|| s.var("AGENT_RELAY_BUZON").filter(|b| !b.trim().is_empty()))
        .unwrap_or_else(|| "unknown".to_string())
}

/// Records `aviso.visto` for every unread row of `buzon`. Fail-open: a read
/// never fails because the trace could not be written.
pub fn marcar_vistos(inbox: &Path, buzon: &str, cuando: &str) {
    let Ok(mensajes) = Mailbox::new(inbox, buzon).and_then(|b| b.messages()) else {
        return;
    };
    let ids: Vec<String> = mensajes
        .iter()
        .filter(|m| m.unread())
        .map(|m| m.id.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return;
    };
    let actor = lector();
    for id in ids {
        let _ = relay_log::aviso::registrar(
            &base,
            buzon,
            &id,
            relay_log::aviso::TIPO_VISTO,
            &json!({}),
            &actor,
            cuando,
        );
    }
}

/// `traza`: prints each step and the verdict; exit 0 only when delivered.
pub fn run(root: &str, buzon: &str, id: &str) -> i32 {
    let inbox = relay_core::inbox::resolve_inbox(Path::new(root));
    let mensajes = match Mailbox::new(&inbox, buzon).and_then(|b| b.messages()) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("relay inbox traza: {e}");
            return 2;
        }
    };
    let log = std::fs::read_to_string(inbox.join(".wakes.log")).unwrap_or_default();
    let hechos = relay_log::conectar(&relay_log::ruta_db(&inbox))
        .and_then(|b| relay_log::aviso::hechos(&b, buzon, id))
        .unwrap_or_default();
    let pasos = relay_avisos::traza::pasos(
        buzon,
        id,
        mensajes.iter().find(|m| m.id == id),
        &log,
        &hechos,
    );
    println!("{}", relay_avisos::traza::informe(&pasos));
    i32::from(pasos.iter().any(|p| !p.ok))
}
