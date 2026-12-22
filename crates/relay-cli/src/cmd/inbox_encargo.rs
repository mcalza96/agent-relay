//! The obligation around `relay inbox send` (`[encargo]`, `[bloqueo]`,
//! a PM's `[decisión]`).
//!
//! Before writing, `--re M-NNN` must name an `[encargo]` still open for the
//! sender and `--objeto` must be `pr:[<repo>#]<N>[@<head>]|ticket:ID` on a
//! message that opens one (fail-closed). There is one resolution route for
//! every `--re`, with or without an object: after delivery
//! `compromiso::responder` closes the answered message row (a `ticket:`
//! per-object commitment only records progress: its outcome closes it, and
//! a further encargo on the same object carries its own object-less row).
//! A new obligation opens its own, with its object (declared, or implied
//! by a `dev-<TICKET>` sender) and watermark.

use relay_notify::mailbox::{SendRequest, SendResult};
use std::path::Path;

/// What the sender declared about the obligation.
pub struct Encargo<'a> {
    /// `--re M-NNN`: the `[encargo]` this message answers.
    pub re: Option<&'a str>,
    /// `--objeto pr:[<repo>#]<N>[@<head>]|ticket:ID`: the object whose event fulfils it.
    pub objeto: Option<&'a str>,
}

/// First `#<digits>` PR reference in `texto`, if any.
fn pr_ref_en(texto: &str) -> Option<String> {
    let bytes = texto.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let inicio = i + 1;
            let mut fin = inicio;
            while fin < bytes.len() && bytes[fin].is_ascii_digit() {
                fin += 1;
            }
            if fin > inicio {
                return Some(texto[inicio..fin].to_string());
            }
            i = fin;
        } else {
            i += 1;
        }
    }
    None
}

/// First existing-ticket token in `texto` (a STATUS row or ticket file of
/// the gestion owning `inbox`), if any.
fn ticket_ref_en(inbox: &Path, texto: &str) -> Option<String> {
    let gestion = relay_config::gestion_de(inbox);
    for token in texto.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))) {
        if token.len() < 2
            || !token.as_bytes()[0].is_ascii_uppercase()
            || !token
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"-_.".contains(&b))
        {
            continue;
        }
        if relay_engine::launch_check::existe_ticket(&gestion, token) {
            return Some(token.to_string());
        }
    }
    None
}

/// The fix text for a `[bloqueo]` or a person's `[encargo]` (`etiqueta`)
/// naming a PR or ticket without `--objeto`, or `Ok(())` when the text
/// names neither.
fn arreglo_objeto(inbox: &Path, etiqueta: &str, texto: &str) -> Result<(), String> {
    if let Some(n) = pr_ref_en(texto) {
        return Err(format!(
            "--objeto: this [{etiqueta}] names #{n} but declares no --objeto; \
             add --objeto pr:{n} so its commitment closes on the PR outcome"
        ));
    }
    if let Some(ticket) = ticket_ref_en(inbox, texto) {
        return Err(format!(
            "--objeto: this [{etiqueta}] names ticket {ticket} but declares no --objeto; \
             add --objeto ticket:{ticket} so its commitment closes on the ticket outcome"
        ));
    }
    Ok(())
}

/// Refuse a wrong `--re` or `--objeto` before anything is written.
pub fn validar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    e: &Encargo<'_>,
) -> Result<(), String> {
    if let Some(objeto) = e.objeto {
        if !relay_log::compromiso::objeto_valido(objeto) {
            return Err(format!(
                "--objeto {objeto}: expected pr:[<repo>#]<N>[@<head>], \
                 ticket:<ID> or rojo:<project>@<test>"
            ));
        }
        if !relay_avisos::compromiso::abre(
            req.text,
            req.sender,
            to,
            true,
            &relay_engine::avisos_real::config_de(inbox),
        ) {
            return Err(format!(
                "--objeto {objeto}: only a message that opens an obligation has an object \
                 (a person's [encargo] to a role mailbox, the PO's included, \
                 [bloqueo], or a PM's [decisión] to the PO)"
            ));
        }
        // A ticket object that can never close is refused before writing
        // (no message, no obligation). `pr:` objects are untouched;
        // without a gestion (fixtures) everything passes.
        if let Some(ticket) = objeto.strip_prefix("ticket:") {
            let gestion = relay_config::gestion_de(inbox);
            if let Some(rechazo) = relay_engine::launch_check::rechazo_objeto(&gestion, ticket) {
                return Err(rechazo);
            }
        }
    }
    // A [bloqueo], or a person's [encargo], that names a PR (`#NNNN`) or
    // an existing ticket must declare --objeto, so the commitment it opens
    // closes on that object's outcome instead of accumulating as a loose
    // question the engine escalates. System notices keep their own
    // objects. A dev sender naming its own ticket is exempt: `registrar`
    // implies that object from the sender name. Only a message that opens
    // a commitment owes an object: one that opens none (to its own sender)
    // would be refused the --objeto it was told to add.
    let etiqueta = relay_avisos::ruteo::etiqueta(req.text);
    let cfg = relay_engine::avisos_real::config_de(inbox);
    let debe_objeto = etiqueta == "bloqueo"
        || (etiqueta == "encargo" && !relay_avisos::ruteo::es_sistema(req.sender));
    if e.objeto.is_none()
        && debe_objeto
        && relay_avisos::compromiso::abre(req.text, req.sender, to, true, &cfg)
        && relay_avisos::compromiso::objeto_implicito(req.sender).is_none()
    {
        arreglo_objeto(inbox, &etiqueta, req.text)?;
    }
    let Some(id) = e.re else {
        return Ok(());
    };
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let fila = relay_log::compromiso::obtener(&base, req.sender, id).map_err(|e| e.to_string())?;
    if fila.is_none() {
        return Err(format!(
            "--re {id}: no open obligation {id} owed by {}",
            req.sender
        ));
    }
    Ok(())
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
/// of a new one (`relay_avisos::compromiso::abre`). A row sent by a system
/// sender never closes by answer (it takes no reply): the delivery still
/// lands, and the row waits for its event. An obligation opens
/// only when the sender has a mailbox a reply can be written to
/// (`tiene_buzon_posible`): without one nobody could close it
/// (RESPONDER-REMITENTE-SIN-SESION).
pub fn registrar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    result: &SendResult,
    e: &Encargo<'_>,
) -> Result<(), String> {
    let implicito = relay_avisos::compromiso::objeto_implicito(req.sender);
    let objeto = e.objeto.or(implicito.as_deref());
    let abre = !result.duplicated
        && relay_avisos::compromiso::abre(
            req.text,
            req.sender,
            to,
            objeto.is_some(),
            &relay_engine::avisos_real::config_de(inbox),
        )
        && relay_engine::destinatario_envio::tiene_buzon_posible(req.sender);
    if e.re.is_none() && !abre {
        return Ok(());
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    if let Some(id) = e.re {
        // A system sender takes no reply (its `inbox send` is refused),
        // so `--re` citing its row never closes it: the message is still
        // delivered, and the commitment waits for its event
        // (COMPROMISO-SIN-SALIDA). Only a person-sent row closes by answer.
        let de_sistema = relay_log::compromiso::obtener(&base, req.sender, id)
            .map_err(|e| e.to_string())?
            .is_some_and(|fila| relay_avisos::ruteo::es_sistema(&fila.de));
        if !de_sistema {
            responder_grupo(inbox, &base, to, req, result, id)?;
        }
    }
    if abre {
        relay_log::compromiso::abrir(
            &base,
            to,
            &result.id,
            req.sender,
            req.when,
            objeto,
            relay_log::compromiso::PLAZO_SECS,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Close the answered row and its linked copies (`orig <buzon> <M-NNN>`
/// group, M-2924): the answer citing the copy closes the original and
/// vice versa. The main close is still by (sender, id).
fn responder_grupo(
    inbox: &Path,
    base: &rusqlite::Connection,
    to: &str,
    req: &SendRequest<'_>,
    result: &SendResult,
    id: &str,
) -> Result<(), String> {
    let cierre = format!("respuesta {} en {to}", result.id);
    relay_log::compromiso::responder(
        base,
        req.sender,
        id,
        &cierre,
        req.when,
        relay_log::compromiso::PLAZO_SECS,
    )
    .map_err(|e| e.to_string())?;
    for (b, i) in grupo_copia_de(inbox, req.sender, id) {
        if b.as_str() == req.sender && i.as_str() == id {
            continue;
        }
        let cierre_grupo = format!("respuesta {} en {to} (grupo {id})", result.id);
        relay_log::compromiso::responder(
            base,
            &b,
            &i,
            &cierre_grupo,
            req.when,
            relay_log::compromiso::PLAZO_SECS,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `--re M-N` to a terminated dev never delivers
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
    let fila = relay_log::compromiso::obtener(&base, sender, re).map_err(|e| e.to_string())?;
    let Some(fila) = fila else {
        return Ok(None);
    };
    if fila.de != to {
        return Ok(None);
    }
    let cierre = format!("solicitante terminado: --re {re} sin entrega a {to}");
    relay_log::compromiso::responder(
        &base,
        sender,
        re,
        &cierre,
        cuando,
        relay_log::compromiso::PLAZO_SECS,
    )
    .map_err(|e| e.to_string())?;
    Ok(Some(format!(
        "{re}: obligación cerrada (solicitante terminado, sin entrega a {to})"
    )))
}

#[cfg(test)]
mod pruebas {
    use super::cerrar_para_terminado;

    const CUANDO: &str = "2026-12-08 15:04 +0000";

    fn mundo(de: &str, id: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).expect("db connects");
        relay_log::compromiso::abrir(
            &base,
            "PM-x",
            id,
            de,
            CUANDO,
            None,
            relay_log::compromiso::PLAZO_SECS,
        )
        .expect("open");
        tmp
    }

    fn abierta(inbox: &std::path::Path, id: &str) -> bool {
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
        relay_log::compromiso::obtener(&base, "PM-x", id)
            .expect("row")
            .is_some()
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

    fn respuesta_a(re: &str) -> (relay_notify::mailbox::SendRequest<'_>, super::Encargo<'_>) {
        (
            relay_notify::mailbox::SendRequest {
                sender: "PM-x",
                text: "[respuesta] listo",
                when: CUANDO,
                ticket: "",
                event: None,
            },
            super::Encargo {
                re: Some(re),
                objeto: None,
            },
        )
    }

    fn resultado() -> relay_notify::mailbox::SendResult {
        relay_notify::mailbox::SendResult {
            id: "M-50".to_string(),
            duplicated: false,
        }
    }

    #[test]
    fn re_citing_a_system_row_never_closes_it() {
        // M-18433: `gate-cola` takes no reply, so answering its row to a
        // third party delivers the message but leaves the commitment for
        // its event (the green gate verdict).
        let tmp = tempfile::tempdir().expect("tempdir");
        let inbox = tmp.path();
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db connects");
        relay_log::compromiso::abrir(
            &base,
            "PM-x",
            "M-9",
            "gate-cola",
            CUANDO,
            Some("gate-test:demo:m::wobbly"),
            relay_log::compromiso::PLAZO_SECS,
        )
        .expect("open");
        let (req, e) = respuesta_a("M-9");
        super::registrar(inbox, "PO", &req, &resultado(), &e).expect("register");
        assert!(abierta(inbox, "M-9"), "a reply closed the system row");
    }

    fn encargo(
        sender: &'static str,
        text: &'static str,
        objeto: Option<&'static str>,
    ) -> Result<(), String> {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
        std::fs::write(
            tmp.path().join(".agent-relay/proyecto.toml"),
            "[roles.pm]\nbuzon = \"PM-x\"\n",
        )
        .expect("config");
        let req = relay_notify::mailbox::SendRequest {
            sender,
            text,
            when: CUANDO,
            ticket: "",
            event: None,
        };
        let e = super::Encargo { re: None, objeto };
        super::validar(tmp.path(), "PM-x", &req, &e)
    }

    #[test]
    fn person_encargo_naming_a_pr_without_objeto_is_refused_with_the_fix() {
        let err = encargo("PO", "[encargo] revisa #2117", None).expect_err("refused");
        assert!(err.contains("[encargo] names #2117"), "{err}");
        assert!(err.contains("add --objeto pr:2117"), "{err}");
    }

    #[test]
    fn person_encargo_naming_a_pr_with_objeto_passes() {
        encargo("PO", "[encargo] revisa #2117", Some("pr:2117")).expect("passes");
    }

    #[test]
    fn person_encargo_naming_nothing_passes() {
        encargo("PO", "[encargo] revisa la cola", None).expect("passes");
    }

    #[test]
    fn system_encargo_naming_a_pr_passes() {
        encargo("vigilante", "[encargo] revisa #2117", None).expect("passes");
    }

    /// An `[encargo]` with a `[roles.po]` mailbox: a person's opens (with
    /// its object, so the send is accepted), a system sender's does not.
    fn encargo_al_po(
        sender: &'static str,
        text: &'static str,
        objeto: Option<&'static str>,
    ) -> Result<(), String> {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
        std::fs::write(
            tmp.path().join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"claude\"\n[roles.pm]\nbuzon = \"PM-x\"\n",
        )
        .expect("config");
        let req = relay_notify::mailbox::SendRequest {
            sender,
            text,
            when: CUANDO,
            ticket: "",
            event: None,
        };
        let e = super::Encargo { re: None, objeto };
        super::validar(tmp.path(), "claude", &req, &e)
    }

    #[test]
    fn person_encargo_to_the_po_with_objeto_passes() {
        encargo_al_po("PO-otro", "[encargo] revisa #227", Some("pr:227")).expect("passes");
        encargo_al_po("PO-otro", "[encargo] revisa la cola", None).expect("passes");
    }

    #[test]
    fn system_encargo_to_the_po_with_objeto_is_refused() {
        let err = encargo_al_po("lanzador", "[encargo] revisa #227", Some("pr:227"))
            .expect_err("refused");
        assert!(
            err.contains("only a message that opens an obligation"),
            "{err}"
        );
        assert!(err.contains("the PO's included"), "{err}");
    }

    #[test]
    fn re_citing_a_person_row_still_closes_it() {
        let tmp = mundo("claude", "M-1");
        let inbox = tmp.path();
        let (req, e) = respuesta_a("M-1");
        super::registrar(inbox, "PO", &req, &resultado(), &e).expect("register");
        assert!(!abierta(inbox, "M-1"), "a reply left the person row open");
    }
}
