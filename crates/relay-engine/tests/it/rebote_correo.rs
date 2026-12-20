//! CORREO-REBOTE: mail to a finished dev returns to its sender instead of
//! dying unread in a dead mailbox; an `[encargo]` with an object closes its
//! commitment as `rebotado`, never overdue.
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::PLAZO_SECS;
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::epoch_of;
use relay_engine::destinatario_envio::dev_terminado;
use relay_notify::mailbox::{Mailbox, SendRequest};

const ABIERTA: &str = "2026-12-08 15:04 +0000";

struct Roles;

impl Ejecutor for Roles {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

fn enviar(inbox: &std::path::Path, de: &str, para: &str, texto: &str) -> String {
    Mailbox::new(inbox, para)
        .expect("mailbox")
        .send(&SendRequest {
            sender: de,
            text: texto,
            when: ABIERTA,
            ticket: "",
            event: None,
        })
        .expect("send")
        .id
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

fn textos(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

fn sin_pendientes(inbox: &std::path::Path, buzon: &str) -> bool {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .iter()
        .all(|m| !m.unread())
}

fn cierre_de(base: &rusqlite::Connection, para: &str, id: &str) -> Option<String> {
    base.query_row(
        "SELECT cierre FROM compromiso WHERE para = ?1 AND id = ?2",
        rusqlite::params![para, id],
        |f| f.get(0),
    )
    .expect("cierre")
}

#[test]
fn unread_mail_to_a_discarded_dev_returns_to_its_sender() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let encargo = enviar(inbox, "PM-rust", "dev-T", "[encargo] haz T");
    let aviso = enviar(inbox, "PM-x", "dev-T", "[aviso] mira esto");
    lanzamiento(inbox, "P1", "ses-vieja", "descartado", "T");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let terminado = |de: &str| dev_terminado(inbox, de);
    let reporte = pasar(&base, inbox, t0, &Roles, &terminado).expect("pass");

    for (buzon, id) in [("PM-rust", &encargo), ("PM-x", &aviso)] {
        let correo = textos(inbox, buzon);
        assert!(
            correo.iter().any(|t| t.starts_with("[aviso]")
                && t.contains(id.as_str())
                // Ids repeat between mailboxes: the bounce names the source.
                && t.contains("rebotado de dev-T")
                && t.contains("el destinatario terminó")),
            "no bounce for {id} in {buzon}: {correo:?} / {:?}",
            reporte.lineas
        );
    }
    assert!(
        sin_pendientes(inbox, "dev-T"),
        "the dead mailbox still has unread mail"
    );
    // A second pass has nothing left to return: the rows are read.
    let antes = textos(inbox, "PM-rust").len();
    pasar(&base, inbox, t0 + 60, &Roles, &terminado).expect("second pass");
    assert_eq!(textos(inbox, "PM-rust").len(), antes, "bounced twice");
}

#[test]
fn a_bounced_encargo_with_object_closes_its_commitment_as_rebotado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = enviar(inbox, "PM-rust", "dev-T", "[encargo] haz T");
    relay_log::compromiso::abrir(
        &base,
        "dev-T",
        &id,
        "PM-rust",
        ABIERTA,
        Some("ticket:T"),
        PLAZO_SECS,
    )
    .expect("open");
    lanzamiento(inbox, "P1", "ses-vieja", "descartado", "T");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let terminado = |de: &str| dev_terminado(inbox, de);
    pasar(&base, inbox, t0 + PLAZO_SECS, &Roles, &terminado).expect("pass");

    assert_eq!(
        cierre_de(&base, "dev-T", &id).as_deref(),
        Some("rebotado"),
        "the commitment did not close as bounced"
    );
    assert!(
        relay_log::compromiso::abiertos(&base)
            .expect("rows")
            .is_empty(),
        "a bounced object commitment stayed open"
    );
}
