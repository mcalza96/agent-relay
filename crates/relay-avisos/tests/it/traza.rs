//! TRAZA-AVISO: each step of a message's path and where it got stuck.
#![allow(clippy::expect_used)]

use relay_avisos::traza::{pasos, veredicto};
use relay_log::aviso::{Hecho, TIPO_VISTO};
use relay_notify::format::Message;
use serde_json::Value;

fn msg(id: &str, sender: &str, text: &str, read: &str) -> Message {
    Message {
        id: id.into(),
        sender: sender.into(),
        sent: "2026-12-09 17:47 +0000".into(),
        text: text.into(),
        read: read.into(),
        ack_by: String::new(),
    }
}

fn visto(actor: &str) -> Hecho {
    Hecho {
        tipo: TIPO_VISTO.into(),
        datos: Value::Null,
        actor: actor.into(),
        ts: "2026-12-09 17:51 +0000".into(),
    }
}

const LOG: &str = "2026-12-09 14:26 -0300 PM-x woke ses_a for M-1\n\
                   2026-12-09 14:48 -0300 PM-x busy: ses_a\n\
                   2026-12-09 14:50 -0300 PM-y woke ses_b for M-9\n\
                   2026-12-09 14:50 -0300 PM-x woke ses_a for M-8 M-9\n";

#[test]
fn a_bare_answer_stops_at_the_decision() {
    let m = msg("M-9", "claude", "[respuesta] D-228 is gone", "unread");
    let p = pasos("PM-x", "M-9", Some(&m), LOG, &[]);
    assert_eq!(p[1].nombre, "decision");
    assert!(!p[1].ok);
    assert!(veredicto(&p).starts_with("stuck at decision"));
}

#[test]
fn a_woken_but_unread_message_stops_at_seen() {
    let m = msg("M-9", "claude", "[encargo] do X", "unread");
    let p = pasos("PM-x", "M-9", Some(&m), LOG, &[]);
    let wake = p.iter().find(|s| s.nombre == "wake").expect("test setup");
    assert!(wake.ok, "{}", wake.detalle);
    assert!(wake.detalle.contains("ses_a for M-8 M-9"));
    assert!(veredicto(&p).starts_with("stuck at seen"));
}

#[test]
fn a_wake_of_another_mailbox_or_id_does_not_count() {
    let m = msg("M-7", "claude", "[encargo] do X", "unread");
    let p = pasos("PM-x", "M-7", Some(&m), LOG, &[]);
    let wake = p.iter().find(|s| s.nombre == "wake").expect("test setup");
    assert!(!wake.ok);
    assert!(
        wake.detalle.contains("woke ses_a for M-8 M-9"),
        "{}",
        wake.detalle
    );
}

#[test]
fn seen_and_acked_is_delivered() {
    let m = msg("M-9", "claude", "[encargo] do X", "2026-12-09 17:55 +0000");
    let p = pasos("PM-x", "M-9", Some(&m), LOG, &[visto("opencode:ses_a")]);
    assert!(p.iter().all(|s| s.ok), "{p:?}");
    assert_eq!(veredicto(&p), "delivered: seen and acked");
}

#[test]
fn a_missing_id_stops_at_written() {
    let p = pasos("PM-x", "M-404", None, LOG, &[]);
    assert_eq!(p.len(), 1);
    assert!(veredicto(&p).starts_with("stuck at written"));
}

#[test]
fn a_seen_fact_enters_once_per_actor() {
    let dir = tempfile::tempdir().expect("test setup");
    let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).expect("test setup");
    let reg = |actor: &str| {
        relay_log::aviso::registrar(&base, "PM-x", "M-9", TIPO_VISTO, &Value::Null, actor, "t")
            .expect("test setup")
    };
    assert!(reg("a"));
    assert!(!reg("a"));
    assert!(reg("b"));
    let h = relay_log::aviso::hechos(&base, "PM-x", "M-9").expect("test setup");
    assert_eq!(h.len(), 2);
    assert!(relay_log::aviso::hechos(&base, "PM-x", "M-8")
        .expect("test setup")
        .is_empty());
}
