//! `envio::enviar` over a temporary inbox (RUST-66 B). Replaces the Python
//! tests of `ruteo.enviar`: one fact groups emitters and wakes once, a read
//! row opens a new message, a text already said is never resent, a new head
//! replaces the unread row, no recipient goes to the owner's assistant and
//! the consultable class only leaves the estado row.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::{enviados, enviar, hecho_enviado, Envio};
use relay_avisos::testkit::EntornoFalso;
use relay_notify::mailbox::Mailbox;
use std::path::Path;

fn mundo(destinos: &[&str]) -> EntornoFalso {
    EntornoFalso {
        destinos: destinos.iter().map(|d| (*d).to_string()).collect(),
        ..EntornoFalso::default()
    }
}

fn filas(root: &Path, buzon: &str) -> Vec<relay_notify::format::Message> {
    Mailbox::new(root, buzon).unwrap().messages().unwrap()
}

fn hecho<'a>(texto: &'a str, remitente: &'a str) -> Envio<'a> {
    Envio {
        clase: "bloqueo",
        remitente,
        texto,
        objeto: Some("PR 7"),
        head: Some("abc"),
        hecho: Some("merge"),
        ..Envio::default()
    }
}

#[test]
fn three_emitters_of_one_fact_share_a_row_and_one_wake() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    let a = enviar(d.path(), &hecho("[bloqueo] uno", "gate-cola"), &m).unwrap();
    let b = enviar(d.path(), &hecho("[bloqueo] dos", "mergear"), &m).unwrap();
    let c = enviar(d.path(), &hecho("[bloqueo] tres", "aprobar"), &m).unwrap();
    assert_eq!((a.clone(), a.clone()), (b, c));
    let rows = filas(d.path(), "claude");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].text.contains("uno") && rows[0].text.contains("dos · [bloqueo] tres"));
    assert!(rows[0].text.ends_with("{clase:bloqueo}"));
    assert_eq!(m.despertados.borrow().len(), 1);
}

#[test]
fn a_text_already_said_is_never_resent_even_past_the_window() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    enviar(d.path(), &hecho("[bloqueo] uno", "gate-cola"), &m).unwrap();
    m.epoch.set(5000.0);
    enviar(d.path(), &hecho("[bloqueo]   uno", "gate-cola"), &m).unwrap();
    assert_eq!(filas(d.path(), "claude").len(), 1);
}

#[test]
fn a_read_row_or_a_closed_window_opens_a_new_message() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    let first = enviar(d.path(), &hecho("[bloqueo] uno", "gate-cola"), &m)
        .unwrap()
        .unwrap();
    Mailbox::new(d.path(), "claude")
        .unwrap()
        .ack(&[first], "2026-12-07T12:01:00-03:00", "claude")
        .unwrap();
    enviar(d.path(), &hecho("[bloqueo] dos", "gate-cola"), &m).unwrap();
    m.epoch.set(5000.0);
    enviar(d.path(), &hecho("[bloqueo] tres", "gate-cola"), &m).unwrap();
    assert_eq!(filas(d.path(), "claude").len(), 3);
    assert_eq!(m.despertados.borrow().len(), 3);
}

#[test]
fn without_a_fact_the_class_key_writes_once_per_mailbox() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude", "PM-rust"]);
    let envio = Envio {
        clase: "tecnico",
        remitente: "registrar-pr",
        texto: "[bloqueo] rojo",
        objeto: Some("#7"),
        head: Some("abc"),
        ..Envio::default()
    };
    let a = enviar(d.path(), &envio, &m).unwrap();
    let b = enviar(d.path(), &envio, &m).unwrap();
    assert_eq!(a, b);
    assert_eq!(filas(d.path(), "claude").len(), 1);
    assert_eq!(filas(d.path(), "PM-rust").len(), 1);
    assert!(hecho_enviado(d.path(), "tecnico", "#7", "abc"));
}

#[test]
fn a_new_head_replaces_the_unread_row_of_the_old_one() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    let mut envio = Envio {
        clase: "bloqueo",
        remitente: "registrar-pr",
        texto: "[bloqueo] firma",
        objeto: Some("#7"),
        head: Some("abc"),
        ..Envio::default()
    };
    enviar(d.path(), &envio, &m).unwrap();
    envio.head = Some("def");
    let nuevo = enviar(d.path(), &envio, &m).unwrap().unwrap();
    let rows = filas(d.path(), "claude");
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].unread());
    assert!(rows[0]
        .text
        .ends_with(&format!("(sistema: reemplazado por {nuevo})")));
    assert!(rows[1].unread());
    let heads: Vec<(String, String)> = enviados(d.path(), "bloqueo", "#7")
        .into_iter()
        .map(|f| (f.head, f.mid))
        .collect();
    assert_eq!(
        heads,
        vec![
            ("abc".to_string(), rows[0].id.clone()),
            ("def".to_string(), nuevo)
        ]
    );
}

/// AVISOS-RESULTADO-A-EVENTO: the mailbox key store is the one dedup; no
/// side file keeps a second record of what went out.
#[test]
fn a_keyed_notice_leaves_no_side_file() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    enviar(d.path(), &hecho("[bloqueo] uno", "gate-cola"), &m).unwrap();
    let envio = Envio {
        clase: "tecnico",
        remitente: "registrar-pr",
        texto: "[bloqueo] rojo",
        objeto: Some("#7"),
        head: Some("abc"),
        ..Envio::default()
    };
    enviar(d.path(), &envio, &m).unwrap();
    assert!(!d.path().join(".hechos.jsonl").exists());
    assert!(hecho_enviado(d.path(), "merge", "PR 7", "abc"));
    assert!(hecho_enviado(d.path(), "tecnico", "#7", "abc"));
}

#[test]
fn no_recipient_goes_to_the_assistant_labelled_for_the_owner() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&[]);
    let envio = Envio {
        clase: "bloqueo",
        remitente: "gate-cola",
        texto: "[bloqueo] sin pm",
        ..Envio::default()
    };
    enviar(d.path(), &envio, &m).unwrap();
    let rows = filas(d.path(), "asistente");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sender, "check");
    assert!(rows[0]
        .text
        .starts_with("[al-dueño] sin pm (sin destinatario para bloqueo"));
}

/// AVISO-UNO-POR-HECHO (b): a technical notice with no technical mailbox
/// goes to the supervisor, never to the owner, and carries no
/// «sin destinatario» label.
#[test]
fn a_technical_notice_without_a_mailbox_goes_to_the_supervisor() {
    let d = tempfile::tempdir().unwrap();
    let m = EntornoFalso {
        supervisor: Some("supervisor".to_string()),
        asistente: "dueno".to_string(),
        ..EntornoFalso::default()
    };
    let envio = Envio {
        clase: "tecnico",
        remitente: "mergear",
        texto: "[bloqueo] #7 merge rechazado · candados",
        objeto: Some("PR 7"),
        head: Some("abc"),
        ..Envio::default()
    };
    enviar(d.path(), &envio, &m).unwrap();
    let rows = filas(d.path(), "supervisor");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sender, "mergear");
    assert!(
        !rows[0].text.contains("sin destinatario"),
        "{}",
        rows[0].text
    );
    assert!(!rows[0].text.starts_with("[al-dueño]"), "{}", rows[0].text);
    assert!(filas(d.path(), "dueno").is_empty());
}

/// AVISOS-SOLO-ACCION lock: the PO mailbox admits only the classes of
/// `ruteo::PO_ROWS`, each with its expected command. Every other class bound for the PO box — by role or by an
/// explicit `pm` naming it — stays the fact already in the event log and
/// writes no row; an invented class fails before writing anything.
#[test]
fn po_box_takes_only_the_classes_that_ask_for_an_act() {
    for clase in relay_avisos::ruteo::Clase::ALL {
        let d = tempfile::tempdir().unwrap();
        let m = EntornoFalso {
            destinos: vec!["PO".to_string()],
            po: Some("PO".to_string()),
            ..EntornoFalso::default()
        };
        let envio = Envio {
            clase: clase.nombre(),
            remitente: "motor",
            texto: "[aviso] hecho registrado",
            ..Envio::default()
        };
        let r = enviar(d.path(), &envio, &m).unwrap();
        let rows = filas(d.path(), "PO");
        if relay_avisos::ruteo::po_allows(clase.nombre()) {
            assert!(
                relay_avisos::ruteo::po_command(clase.nombre()).is_some(),
                "{} admitted without an expected command",
                clase.nombre()
            );
            assert_eq!(rows.len(), 1, "{} must land in the PO box", clase.nombre());
            assert!(r.is_some(), "{} lands", clase.nombre());
        } else {
            assert!(
                rows.is_empty(),
                "{} must stay a fact for the PO box: {:?}",
                clase.nombre(),
                rows.iter().map(|r| &r.text).collect::<Vec<_>>()
            );
            assert_eq!(r, None, "{} writes nothing", clase.nombre());
        }
    }
    // The box that signs is often the PO box, and the owner's assistant
    // falls back to it: neither notice may vanish there.
    for clase in ["firma", "al-dueno", "autorizacion", "decision", "bloqueo"] {
        assert!(relay_avisos::ruteo::po_allows(clase), "{clase}");
    }
    for clase in ["tecnico", "resultado", "estado"] {
        assert!(!relay_avisos::ruteo::po_allows(clase), "{clase}");
    }
    // An explicit `pm` naming the PO box is bound by the same lock.
    let d = tempfile::tempdir().unwrap();
    let m = EntornoFalso {
        po: Some("PO".to_string()),
        ..EntornoFalso::default()
    };
    let envio = Envio {
        clase: "tecnico",
        remitente: "dev_worktree",
        texto: "[listo] T-1 abc gate verde",
        pm: Some("PO"),
        ..Envio::default()
    };
    assert_eq!(enviar(d.path(), &envio, &m).unwrap(), None);
    assert!(filas(d.path(), "PO").is_empty());
    // An invented class outside the table fails before writing.
    let envio = Envio {
        clase: "clase-inventada",
        remitente: "motor",
        texto: "[aviso] hecho registrado",
        ..Envio::default()
    };
    assert!(enviar(d.path(), &envio, &m).is_err());
    assert!(filas(d.path(), "PO").is_empty());
}

/// AVISOS-SOLO-ACCION point 3: a dev result with no recipient stays a
/// fact for the engine; it never falls to the owner (`[al-dueño]`).
#[test]
fn a_result_without_recipient_stays_a_fact() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&[]);
    let envio = Envio {
        clase: "resultado",
        remitente: "lanzador",
        texto: "[aviso] pedido T-1 termino sin entregar",
        ..Envio::default()
    };
    assert_eq!(enviar(d.path(), &envio, &m).unwrap(), None);
    let rows = filas(d.path(), "asistente");
    assert!(
        rows.is_empty(),
        "no [al-dueño] row: {:?}",
        rows.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
}

#[test]
fn the_explicit_pm_wins_and_duplicates_collapse() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude", "claude"]);
    let envio = Envio {
        clase: "firma",
        remitente: "registrar-pr",
        texto: "[encargo] firma #7",
        ..Envio::default()
    };
    enviar(d.path(), &envio, &m).unwrap();
    assert_eq!(filas(d.path(), "claude").len(), 1);
    let al_pm = Envio {
        pm: Some("PM-rust"),
        ..envio
    };
    enviar(d.path(), &al_pm, &m).unwrap();
    assert_eq!(filas(d.path(), "PM-rust").len(), 1);
}

#[test]
fn a_consultable_class_only_leaves_the_estado_row() {
    let g = tempfile::tempdir().unwrap();
    let root = g.path().join("inbox");
    std::fs::create_dir_all(&root).unwrap();
    let m = mundo(&["claude"]);
    let envio = Envio {
        clase: "estado",
        remitente: "mergear",
        texto: "[aviso] merge ok",
        pr: Some(7),
        objeto: Some("o/r#7"),
        head: Some("abc"),
        ..Envio::default()
    };
    assert_eq!(enviar(&root, &envio, &m).unwrap(), None);
    assert!(filas(&root, "claude").is_empty());
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    assert!(relay_log::notice::state_sent(&base, "estado", "o/r#7", "abc").unwrap());
    assert!(
        !g.path().join(".sesiones/estado-avisos.jsonl").exists(),
        "the retired file stays untouched"
    );
}

#[test]
fn an_unknown_class_fails_before_writing() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["claude"]);
    let envio = Envio {
        clase: "inventada",
        remitente: "mergear",
        texto: "[aviso] x",
        ..Envio::default()
    };
    assert!(enviar(d.path(), &envio, &m).is_err());
    assert!(filas(d.path(), "claude").is_empty());
}

/// One typed event row (the filter reads `pedido`, `tipo` and the head in
/// `datos`; the rest is the schema's filler).
fn evento(root: &Path, pedido: &str, tipo: &str, head: Option<&str>) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let datos = match head {
        Some(h) => serde_json::json!({tipo: {"head": h}}),
        None => serde_json::json!({tipo: {}}),
    };
    relay_log::conectar(&relay_log::ruta_db(root))
        .unwrap()
        .execute(
            "INSERT INTO eventos(pedido,tipo,datos,actor,ts,origen)
             VALUES(?1,?2,?3,'test','2026-12-20T00:00:00Z',?4)",
            rusqlite::params![pedido, tipo, datos.to_string(), format!("test:{tipo}:{n}")],
        )
        .unwrap();
}

fn h(c: char) -> String {
    c.to_string().repeat(40)
}

/// AVISO-HEAD-VIGENTE (a): a reviewer verdict about a head the order already
/// left (a newer `PrAbierta`) never reaches the mailbox.
#[test]
fn a_review_of_a_replaced_head_is_not_sent() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["PM-x"]);
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('a')));
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('b')));
    let envio = Envio {
        clase: "resultado",
        remitente: "revisor",
        texto: "[aviso] ronda del head viejo",
        ticket: Some("T-1"),
        objeto: Some("revision:T-1--PM-x--1"),
        head: Some(&h('a')),
        ..Envio::default()
    };
    assert_eq!(enviar(d.path(), &envio, &m).unwrap(), None);
    assert!(filas(d.path(), "PM-x").is_empty());
}

/// AVISO-HEAD-VIGENTE (a): a `Devuelto` after the `PrAbierta` also retires
/// notices about that head.
#[test]
fn a_review_after_the_return_is_not_sent() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["PM-x"]);
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('a')));
    evento(d.path(), "T-1--PM-x--1", "Devuelto", None);
    let envio = Envio {
        clase: "resultado",
        remitente: "revisor",
        texto: "[aviso] ronda devuelta",
        ticket: Some("T-1"),
        objeto: Some("revision:T-1--PM-x--1"),
        head: Some(&h('a')),
        ..Envio::default()
    };
    assert_eq!(enviar(d.path(), &envio, &m).unwrap(), None);
    assert!(filas(d.path(), "PM-x").is_empty());
}

/// AVISO-HEAD-VIGENTE: a delivery after a return names a head no
/// `PrAbierta` registered yet: it is not stale and its notice goes out.
#[test]
fn a_delivery_of_a_new_head_after_a_return_is_sent() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["PM-x"]);
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('a')));
    evento(d.path(), "T-1--PM-x--1", "Devuelto", None);
    let envio = Envio {
        clase: "tecnico",
        remitente: "dev_worktree",
        texto: "[listo] T-1 entrega nueva",
        ticket: Some("T-1--PM-x--1"),
        objeto: Some("T-1"),
        head: Some(&h('b')),
        ..Envio::default()
    };
    assert!(enviar(d.path(), &envio, &m).unwrap().is_some());
    assert_eq!(filas(d.path(), "PM-x").len(), 1);
}

/// AVISO-HEAD-VIGENTE (c): the notice about the current head goes out.
#[test]
fn a_review_of_the_current_head_is_sent() {
    let d = tempfile::tempdir().unwrap();
    let m = mundo(&["PM-x"]);
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('a')));
    evento(d.path(), "T-1--PM-x--1", "PrAbierta", Some(&h('b')));
    let envio = Envio {
        clase: "resultado",
        remitente: "revisor",
        texto: "[aviso] ronda del head vigente",
        ticket: Some("T-1"),
        objeto: Some("revision:T-1--PM-x--1"),
        head: Some(&h('b')),
        ..Envio::default()
    };
    assert!(enviar(d.path(), &envio, &m).unwrap().is_some());
    assert_eq!(filas(d.path(), "PM-x").len(), 1);
}
