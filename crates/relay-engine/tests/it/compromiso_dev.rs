//! COMPROMISO C3: the dev resume is the dev rung of the commitments
//! ladder. An idle dev holder gets up to `n_dev` pushes («tu turno terminó
//! sin entregar»); past that its commitment closes «titular terminado»
//! and the PM's commitment on the same ticket takes the progress and the
//! push. A holder nobody can reach (finished dev, mailbox of no role and
//! no registered PM) closes the same way, without ever reaching the
//! owner, and the ticket stays owed by its PM.
#![allow(clippy::expect_used)]

use std::cell::RefCell;
use std::collections::HashMap;

use relay_avisos::compromiso::{Titular, PLAZO_SECS};
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

/// Executor whose holder reachability and ticket PM the test sets.
struct Mundo {
    titulares: RefCell<HashMap<String, Titular>>,
    pm: Option<String>,
}

impl Mundo {
    fn con_titular(buzon: &str, titular: Titular) -> Self {
        let mut titulares = HashMap::new();
        titulares.insert(buzon.to_string(), titular);
        Self {
            titulares: RefCell::new(titulares),
            pm: Some("PM-x".to_string()),
        }
    }
}

impl Ejecutor for Mundo {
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
    fn titular(&self, buzon: &str) -> Titular {
        self.titulares
            .borrow()
            .get(buzon)
            .copied()
            .unwrap_or(Titular::Existe)
    }
    fn pm_del_ticket(&self, _ticket: &str) -> Option<String> {
        self.pm.clone()
    }
}

fn textos(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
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
fn an_idle_dev_gets_n_dev_pushes_then_the_pm_takes_over() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let mundo = Mundo::con_titular("dev-T", Titular::IdleSinEntrega);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "dev-T",
        "T--PM-x--1",
        "PM-x",
        ABIERTA,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open the dev commitment");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &mundo, &|_: &str| false).expect("pass");

    pasa(t0 + PLAZO_SECS - 60);
    assert!(textos(inbox, "dev-T").is_empty(), "pushed inside the term");

    pasa(t0 + PLAZO_SECS);
    let dev = textos(inbox, "dev-T");
    assert_eq!(dev.len(), 1, "{dev:?}");
    assert!(
        dev[0].contains("Tu turno terminó sin entregar T"),
        "{}",
        dev[0]
    );
    assert!(dev[0].contains("Reanudación 1 de 2"), "{}", dev[0]);
    assert!(textos(inbox, "PM-x").is_empty(), "the PM hears nothing yet");

    pasa(t0 + PLAZO_SECS + 60);
    assert_eq!(
        textos(inbox, "dev-T").len(),
        1,
        "the push restarts the clock"
    );

    pasa(t0 + 2 * PLAZO_SECS);
    let dev = textos(inbox, "dev-T");
    assert_eq!(dev.len(), 2, "{dev:?}");
    assert!(dev[1].contains("Reanudación 2 de 2"), "{}", dev[1]);
    assert!(textos(inbox, "PM-x").is_empty(), "the PM hears nothing yet");
    assert!(textos(inbox, "claude").is_empty(), "escalated in vain");

    pasa(t0 + 3 * PLAZO_SECS);
    assert_eq!(
        cierre_de(&base, "dev-T", "T--PM-x--1").as_deref(),
        Some("titular terminado"),
        "past n_dev the dev commitment closes"
    );
    assert_eq!(textos(inbox, "dev-T").len(), 2, "no third push");
    assert!(
        relay_log::compromiso::abierta_en(&base, "PM-x", "ticket:T")
            .expect("pm row")
            .is_some(),
        "the ticket stays owed by its PM"
    );
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "the PM push comes a term after the progress"
    );

    pasa(t0 + 4 * PLAZO_SECS);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "one PM push: {pm:?}");
    assert!(
        pm[0].contains("el ticket T sigue sin integrarse"),
        "{}",
        pm[0]
    );
    assert!(
        pm[0].contains("Lánzalo, recórtalo") && pm[0].contains("dropped"),
        "{}",
        pm[0]
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "the owner was told at the PM's first term"
    );
    assert!(
        relay_log::compromiso::abierta_en(&base, "PM-x", "ticket:T")
            .expect("pm row")
            .is_some(),
        "the PM commitment closed at its push"
    );
}

#[test]
fn a_gone_holder_closes_without_reaching_the_owner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let mundo = Mundo::con_titular("PO", Titular::Terminado);
    mundo
        .titulares
        .borrow_mut()
        .insert("dev-GONE".to_string(), Titular::Terminado);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PO",
        "M-1",
        "PM-x",
        ABIERTA,
        Some("ticket:T2"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open ghost row");
    relay_log::compromiso::abrir(
        &base,
        "dev-GONE",
        "P-1",
        "PM-x",
        ABIERTA,
        Some("ticket:GONE"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open finished dev row");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    let reporte = pasar(&base, inbox, t0 + 9 * PLAZO_SECS, &mundo, &|_: &str| false).expect("pass");

    assert_eq!(
        cierre_de(&base, "PO", "M-1").as_deref(),
        Some("titular terminado")
    );
    assert_eq!(
        cierre_de(&base, "dev-GONE", "P-1").as_deref(),
        Some("titular terminado")
    );
    assert_eq!(reporte.escalados, 0, "nothing escalated: {reporte:?}");
    assert!(
        textos(inbox, "claude").is_empty(),
        "no [al-dueño] for a holder nobody can reach"
    );
    assert!(textos(inbox, "PO").is_empty(), "wrote to the ghost mailbox");
    for ticket in ["ticket:T2", "ticket:GONE"] {
        assert!(
            relay_log::compromiso::abierta_en(&base, "PM-x", ticket)
                .expect("pm row")
                .is_some(),
            "the PM lost the debt on {ticket}"
        );
    }
}

#[test]
fn a_busy_dev_is_never_pushed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let mundo = Mundo::con_titular("dev-T", Titular::Existe);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "dev-T",
        "T--PM-x--1",
        "PM-x",
        ABIERTA,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open the dev commitment");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 10 * PLAZO_SECS, &mundo, &|_: &str| false).expect("pass");

    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1,
        "a busy dev's commitment closed"
    );
    assert!(textos(inbox, "dev-T").is_empty(), "pushed a working dev");
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated over a working dev"
    );
}
