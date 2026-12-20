//! EVENTOS-TRABADOS: a ticket only its PM can unstick opens one commitment
//! to that PM; waiting on other work opens none; the commitment outlives
//! the condition (only the outcome closes it) and the pass reminds it.
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::PLAZO_SECS;
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_avisos::trabados::{abrir, bloqueados, de_lanzables, soltar, Fila};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const CUANDO: &str = "2026-12-08 15:04 +0000";

struct Tecnica;

impl Ejecutor for Tecnica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "tecnica").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

fn fila(ticket: &str, pm: Option<&str>, motivo: Option<&str>) -> Fila {
    Fila {
        ticket: ticket.to_string(),
        pm: pm.map(str::to_string),
        motivo: motivo.map(str::to_string),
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

#[test]
fn actionable_and_waiting_motives_become_facts() {
    let filas = [
        fila("A", Some("PM-x"), None),
        fila("B", Some("PM-x"), Some("dependencia abierta: Z")),
        fila("C", None, Some("sin PM dueño para la lane")),
        fila("D", Some("PM-x"), Some("espera a Z")),
        fila("E", Some("PM-x"), Some("dependencia abierta: Z")),
        fila("F", Some("PM-x"), Some("pedido abierto: F--PM-x--1")),
        fila("G", Some("PM-x"), Some("cupo lleno")),
        // LANZADOR-AUTO-IDENTIDAD's ticket-declared dependency waits too
        // (2026-12-12: FUENTE-UNICA-S3..S8 escalated to the owner).
        fila(
            "H",
            Some("PM-x"),
            Some("dependencia declarada en el ticket: FUENTE-UNICA-S2"),
        ),
    ];
    let trabados = de_lanzables(&filas, "claude");
    let vistos: Vec<(&str, &str, &str)> = trabados
        .iter()
        .map(|t| (t.ticket.as_str(), t.para.as_str(), t.clase))
        .collect();
    assert_eq!(
        vistos,
        vec![
            ("A", "PM-x", "lanzable"),
            ("B", "PM-x", "espera-dep"),
            ("C", "claude", "sin-pm"),
            ("E", "PM-x", "espera-dep"),
            ("H", "PM-x", "espera-dep"),
        ]
    );
}

/// COMPROMISO-C2 criterion 5: a ticket waiting on an open dependency
/// merges the waiting fact silently — no notice reaches the holder.
#[test]
fn a_dependency_wait_merges_silently_with_no_notice() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let vigentes = de_lanzables(
        &[fila(
            "CONS-MAQUINA",
            Some("PM-rust"),
            Some("dependencia abierta: FUENTE-UNICA-R4"),
        )],
        "claude",
    );
    let lineas = abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO").expect("ensure");
    assert!(lineas.is_empty(), "{lineas:?}");
    assert!(
        textos(inbox, "PM-rust").is_empty(),
        "the holder got a notice for a ticket it cannot move"
    );
    let rows = relay_log::compromiso::abiertas_de(&base, "PM-rust").expect("rows");
    assert_eq!(rows.len(), 1);
    let hechos = relay_avisos::siguiente::hechos_de(&rows[0]);
    assert_eq!(
        relay_avisos::siguiente::siguiente(rows[0].objeto.as_deref(), &hechos),
        relay_avisos::siguiente::Accion::WaitingDependency {
            ticket: "CONS-MAQUINA".to_string(),
            waiting_on: "FUENTE-UNICA-R4".to_string(),
        }
    );
}

#[test]
fn a_stuck_ticket_opens_one_commitment_that_reminds_and_outlives_the_condition() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(CUANDO).expect("epoch");
    let vigentes = de_lanzables(&[fila("B", Some("PM-x"), None)], "claude");

    let abiertas = abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO").expect("open");
    assert_eq!(abiertas.len(), 1, "{abiertas:?}");
    // A second pass with the same condition opens nothing more.
    assert!(abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO",)
        .expect("again")
        .is_empty());
    let recibidos = textos(inbox, "PM-x");
    assert_eq!(recibidos.len(), 1);
    assert!(
        recibidos[0].starts_with("[encargo] B: está lanzable"),
        "{recibidos:?}"
    );

    // T1e reminds it after one term.
    pasar(&base, inbox, t0 + PLAZO_SECS, &Tecnica, &|_: &str| false).expect("pass");
    assert_eq!(textos(inbox, "PM-x").len(), 2, "no reminder");

    // No longer stuck, but the ticket is still owed until its
    // outcome; nothing but the outcome closes it.
    assert!(abrir(&base, inbox, &[], "claude", CUANDO, "PO",)
        .expect("unstuck")
        .is_empty());
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );
}

#[test]
fn an_answer_records_progress_and_never_closes_the_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let vigentes = de_lanzables(&[fila("A", Some("PM-x"), None)], "claude");
    abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO").expect("open");
    let id = relay_log::compromiso::abiertos(&base).expect("rows")[0]
        .id
        .clone();
    assert!(relay_log::compromiso::responder(
        &base,
        "PM-x",
        &id,
        "respuesta M-9 en claude",
        CUANDO,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));

    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "an answer closed a ticket commitment");
    assert_eq!(filas[0].progreso_ts.as_deref(), Some(CUANDO));
    assert!(
        abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO",)
            .expect("again")
            .is_empty(),
        "a second commitment opened for the same holder and ticket"
    );
}

#[test]
fn only_the_last_blocked_launch_of_a_ticket_is_stuck() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    for (id, status, ts) in [
        ("R--PM-x--1", "blocked", "2026-12-07T21:54:00Z"),
        ("S--PM-y--1", "blocked", "2026-12-07T10:00:00Z"),
        ("S--PM-y--2", "launching", "2026-12-07T11:00:00Z"),
        ("C--PM-y--1", "closed", "2026-12-05T02:00:00Z"),
        ("C--PM-y--2", "blocked", "2026-12-05T11:00:00Z"),
    ] {
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES (?1, ?2, 'h', 's', ?3)",
            rusqlite::params![
                id,
                format!("{{\"status\":\"{status}\",\"pm\":\"PM-x\",\"error\":\"instala\"}}"),
                ts
            ],
        )
        .expect("recibo");
    }
    let trabados = bloqueados(&base, "claude", &|b| b == "PM-x").expect("blocked");
    assert_eq!(trabados.len(), 1, "{trabados:?}");
    assert_eq!(
        (trabados[0].ticket.as_str(), trabados[0].clase),
        ("R", "bloqueado")
    );
    assert!(matches!(&trabados[0].stuck,
            relay_avisos::siguiente::Stuck::BlockedLaunch(detalle) if detalle.contains("R--PM-x--1")));
}

/// A ticket that leaves `lanzables` (its request got delivered) keeps its
/// commitment but drops the stale «lanzable» fact (12-12:
/// NR-ENGINE-DESPERTAR alarmed «está lanzable» after R2 delivered).
#[test]
fn a_ticket_no_longer_stuck_drops_its_stale_fact() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let vigentes = de_lanzables(&[fila("A", Some("PM-x"), None)], "claude");
    abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO").expect("open");
    assert_eq!(soltar(&base, &vigentes, 0, 1800).expect("still stuck"), 0);

    assert_eq!(soltar(&base, &[], 0, 1800).expect("unstuck"), 1);
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "the commitment must outlive the condition");
    let hechos = relay_avisos::siguiente::hechos_de(&filas[0]);
    assert_eq!(hechos.stuck, None);
    assert_eq!(
        relay_avisos::siguiente::siguiente(filas[0].objeto.as_deref(), &hechos),
        relay_avisos::siguiente::Accion::TicketOwed {
            ticket: "A".to_string()
        }
    );
}
