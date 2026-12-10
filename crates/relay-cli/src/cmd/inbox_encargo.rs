//! EVENTOS-T1e/T1f, OBLIGATIONS-ONE-STORE: the obligation around
//! `relay inbox send` (`[encargo]`, `[bloqueo]`, a PM's `[decisión]`).
//!
//! Before writing, `--re M-NNN` must name an `[encargo]` still open for the
//! sender and `--objeto` must be `pr:[<repo>#]<N>[@<head>]|ticket:ID` on a
//! message that opens one (fail-closed). After delivery the answered row
//! closes and a new obligation opens its own, with its object (declared, or
//! implied by a `dev-<TICKET>` sender) and watermark.

use relay_notify::mailbox::{SendRequest, SendResult};
use std::path::{Path, PathBuf};

/// What the sender declared about the obligation.
pub struct Encargo<'a> {
    /// `--re M-NNN`: the `[encargo]` this message answers.
    pub re: Option<&'a str>,
    /// `--objeto pr:[<repo>#]<N>[@<head>]|ticket:ID`: the object whose event fulfils it.
    pub objeto: Option<&'a str>,
}

/// Refuse a wrong `--re` or `--objeto` before anything is written.
pub fn validar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    e: &Encargo<'_>,
) -> Result<(), String> {
    if let Some(objeto) = e.objeto {
        if !relay_log::encargos::objeto_valido(objeto) {
            return Err(format!(
                "--objeto {objeto}: expected pr:[<repo>#]<N>[@<head>] or ticket:<ID>"
            ));
        }
        if !relay_avisos::encargos::abre(req.text, req.sender, to, true) {
            return Err(format!(
                "--objeto {objeto}: only a message that opens an obligation has an object \
                 ([encargo] to a PM-*, [bloqueo], or a PM's [decisión] to the PO)"
            ));
        }
        // ENCARGO-OBJETO-CERRABLE: a ticket object that can never close is
        // refused before writing (no message, no obligation). `pr:` objects
        // are untouched; without a gestion (fixtures) everything passes.
        if let Some(ticket) = objeto.strip_prefix("ticket:") {
            let gestion = gestion_de_buzon(inbox);
            if let Some(rechazo) = relay_engine::launch_check::rechazo_objeto(&gestion, ticket) {
                return Err(rechazo);
            }
        }
    }
    let Some(id) = e.re else {
        return Ok(());
    };
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let fila = relay_log::encargos::obtener(&base, req.sender, id).map_err(|e| e.to_string())?;
    let Some(fila) = fila else {
        return Err(format!(
            "--re {id}: no open obligation {id} owed by {}",
            req.sender
        ));
    };
    if relay_avisos::ruteo::etiqueta(req.text) == "respuesta" && !to.starts_with("PM-") {
        if let Some(objeto) = fila.objeto.as_deref() {
            return Err(format!(
                "--re {id}: se cierra solo cuando el pedido se lanza o se entrega; \
                 no respondas (tiene objeto {objeto})"
            ));
        }
    }
    Ok(())
}

/// The gestion owning `buzon`: `<gestion>/inbox` → `gestion`, else itself
/// (mirrors `skill_al_dia::gestion_de_buzon`): STATUS rows live next to the
/// inbox, so a bare inbox without them (fixtures) skips the closable check.
fn gestion_de_buzon(buzon: &Path) -> PathBuf {
    if buzon.file_name().is_some_and(|n| n == "inbox") {
        buzon
            .parent()
            .map_or_else(|| buzon.to_path_buf(), Path::to_path_buf)
    } else {
        buzon.to_path_buf()
    }
}

/// `(mailbox, id, text)` of every live message, skipping unreadable
/// mailboxes (best-effort: the main close below already ran its own checks).
fn pares_copia(inbox: &Path) -> Vec<(String, String, String)> {
    let mut pares = Vec::new();
    let Ok(buzones) = relay_notify::mailbox::mailboxes(inbox) else {
        return pares;
    };
    for buzon in buzones {
        let mensajes =
            relay_notify::mailbox::Mailbox::new(inbox, &buzon).and_then(|m| m.messages());
        let Ok(mensajes) = mensajes else { continue };
        for m in mensajes {
            pares.push((buzon.clone(), m.id, m.text));
        }
    }
    pares
}

/// Group linked to `(de, id)` through BLOQUEO-AL-DECISOR copies (M-2924).
fn grupo_copia_de(inbox: &Path, de: &str, id: &str) -> Vec<(String, String)> {
    let pares = pares_copia(inbox);
    let vista: Vec<(&str, &str, &str)> = pares
        .iter()
        .map(|(b, i, t)| (b.as_str(), i.as_str(), t.as_str()))
        .collect();
    relay_avisos::autorizacion::grupo_copia(&vista, de, id)
}

/// After a delivery, close the answered `[encargo]` and open the obligation
/// of a new one (`relay_avisos::encargos::abre`).
pub fn registrar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    result: &SendResult,
    e: &Encargo<'_>,
) -> Result<(), String> {
    let implicito = relay_avisos::encargos::objeto_implicito(req.sender);
    let objeto = e.objeto.or(implicito.as_deref());
    let abre = !result.duplicated
        && relay_avisos::encargos::abre(req.text, req.sender, to, objeto.is_some());
    if e.re.is_none() && !abre {
        return Ok(());
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    if let Some(id) = e.re {
        let cierre = format!("respuesta {} en {to}", result.id);
        relay_log::encargos::cerrar(&base, req.sender, id, &cierre, req.when)
            .map_err(|e| e.to_string())?;
        // M-2924: la respuesta que cita la copia cierra el original y
        // viceversa: el grupo enlazado por `(orig <buzon> <M-NNN>)` cierra
        // junto. El cierre principal sigue siendo por (remitente, id).
        for (b, i) in grupo_copia_de(inbox, req.sender, id) {
            if b.as_str() == req.sender && i.as_str() == id {
                continue;
            }
            let cierre_grupo = format!("respuesta {} en {to} (grupo {id})", result.id);
            relay_log::encargos::cerrar(&base, &b, &i, &cierre_grupo, req.when)
                .map_err(|e| e.to_string())?;
        }
    }
    if abre {
        relay_log::encargos::abrir(&base, to, &result.id, req.sender, req.when, objeto)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// OBLIGACION-DEV-TERMINADO: `--re M-N` to a terminated dev never delivers
/// (nobody reads it) but closes the obligation it answers. Terminated is the
/// same predicate that refuses the send (`dev_terminado`); without it the
/// caller keeps the current rejection. `Ok(Some(line))` when an open
/// obligation owed by `sender` closed; `Ok(None)` when `re` names none.
pub fn cerrar_para_terminado(
    inbox: &Path,
    to: &str,
    sender: &str,
    re: &str,
    cuando: &str,
) -> Result<Option<String>, String> {
    if !relay_engine::destinatario_envio::dev_terminado(inbox, to) {
        return Ok(None);
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let fila = relay_log::encargos::obtener(&base, sender, re).map_err(|e| e.to_string())?;
    let Some(fila) = fila else {
        return Ok(None);
    };
    if fila.de != to {
        return Ok(None);
    }
    let cierre = format!("solicitante terminado: --re {re} sin entrega a {to}");
    relay_log::encargos::cerrar(&base, sender, re, &cierre, cuando).map_err(|e| e.to_string())?;
    Ok(Some(format!(
        "{re}: obligación cerrada (solicitante terminado, sin entrega a {to})"
    )))
}

#[cfg(test)]
mod pruebas {
    use super::cerrar_para_terminado;

    const CUANDO: &str = "2026-12-08 15:04 +0000";

    /// Temp opencode store with `ses-viva-cli` busy, shared by the tests
    /// below (same value on every call, so parallel tests never clash).
    /// Titles avoid `dev ` so no live-process check orphans the session.
    fn fondo_ocupado() {
        static FONDO: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let tmp = FONDO.get_or_init(|| {
            let tmp = tempfile::tempdir().expect("tempdir");
            let db = tmp.path().join("opencode.db");
            let base = rusqlite::Connection::open(&db).expect("opencode db");
            base.execute_batch(
                "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
                 time_busy INTEGER, time_idle INTEGER, title TEXT)",
            )
            .expect("schema");
            base.execute(
                "INSERT INTO session_v2 (id, time_archived, time_busy, time_idle, title) \
                 VALUES ('ses-viva-cli', NULL, 200, 100, 'PM-x')",
                [],
            )
            .expect("row");
            tmp
        });
        std::env::set_var("OPENCODE_DB", tmp.path().join("opencode.db"));
    }

    fn mundo(de: &str, id: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).expect("db connects");
        relay_log::encargos::abrir(&base, "PM-x", id, de, CUANDO, None).expect("open");
        tmp
    }

    fn lanzamiento(inbox: &std::path::Path, id: &str, sesion: &str, estado: &str, ticket: &str) {
        use std::io::Write;
        let dir = inbox.join(".lanzar");
        std::fs::create_dir_all(&dir).expect("lanzar");
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("log"))
            .expect("log");
        writeln!(
            log,
            r#"{{"id": "{id}", "session": "{sesion}", "status": "{estado}", "ticket": "{ticket}"}}"#,
        )
        .expect("line");
    }

    fn abierta(inbox: &std::path::Path, id: &str) -> bool {
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
        relay_log::encargos::abierto(&base, "PM-x", id).expect("row")
    }

    #[test]
    fn re_to_a_terminated_dev_closes_without_delivering() {
        let tmp = mundo("dev-T1", "M-1");
        let inbox = tmp.path();
        std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
        std::fs::write(
            inbox.join(".lanzar").join("P-T1.delivery"),
            r#"{"ticket": "T1", "status": "descartado"}"#,
        )
        .expect("receipt");

        let linea = cerrar_para_terminado(inbox, "dev-T1", "PM-x", "M-1", CUANDO)
            .expect("db")
            .expect("closes");
        assert!(linea.contains("solicitante terminado"), "{linea}");
        assert!(!abierta(inbox, "M-1"), "the obligation stays open");
        assert!(
            !inbox.join("dev-T1.md").exists(),
            "a message reached a terminated dev"
        );
    }

    #[test]
    fn re_to_a_live_dev_keeps_the_rejection() {
        fondo_ocupado();
        let tmp = mundo("dev-VIVO", "M-8");
        let inbox = tmp.path();
        lanzamiento(inbox, "P9", "ses-viva-cli", "lanzado", "VIVO");

        assert_eq!(
            cerrar_para_terminado(inbox, "dev-VIVO", "PM-x", "M-8", CUANDO).expect("db"),
            None,
            "a live dev keeps the send rejection"
        );
        assert!(abierta(inbox, "M-8"), "the rejection closed the row");
    }

    #[test]
    fn re_naming_nothing_keeps_the_rejection() {
        let tmp = mundo("dev-T1", "M-1");
        let inbox = tmp.path();

        assert_eq!(
            cerrar_para_terminado(inbox, "dev-T1", "PM-x", "M-999", CUANDO).expect("db"),
            None,
            "--re without an open obligation closes nothing"
        );
        assert!(abierta(inbox, "M-1"), "the rejection closed the row");
    }

    #[test]
    fn re_for_another_requester_keeps_the_rejection() {
        let tmp = mundo("dev-OTRO", "M-1");
        let inbox = tmp.path();

        assert_eq!(
            cerrar_para_terminado(inbox, "dev-T1", "PM-x", "M-1", CUANDO).expect("db"),
            None,
            "a reply to another dev closes nothing"
        );
        assert!(abierta(inbox, "M-1"), "the rejection closed the row");
    }

    #[test]
    fn non_dev_destination_keeps_the_rejection() {
        let tmp = mundo("dev-T1", "M-1");
        let inbox = tmp.path();

        assert_eq!(
            cerrar_para_terminado(inbox, "PM-x", "PM-x", "M-1", CUANDO).expect("db"),
            None,
            "a non-dev destination never closes"
        );
    }
}
