//! EVENTOS-TRABADOS: a ticket only its PM can unstick opens one obligation
//! to that PM; waiting on other work opens none; the obligation closes when
//! the condition goes away, and the T1e pass reminds and escalates it.
#![allow(clippy::expect_used)]

use relay_avisos::drenar::{pasar, Ejecutor};
use relay_avisos::encargos::PLAZO_SECS;
use relay_avisos::obligaciones::epoch_of;
use relay_avisos::trabados::{abrir, bloqueados, de_lanzables, resolver, Fila};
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
fn only_motives_the_pm_can_act_on_are_stuck() {
    let filas = [
        fila("A", Some("PM-x"), None),
        fila("B", Some("PM-x"), Some("sin archivos declarados")),
        fila("C", None, Some("sin PM dueño para la lane")),
        fila("D", Some("PM-x"), Some("espera a Z")),
        fila("E", Some("PM-x"), Some("dependencia abierta: Z")),
        fila("F", Some("PM-x"), Some("pedido abierto: F--PM-x--1")),
        fila("G", Some("PM-x"), Some("cupo lleno")),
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
            ("B", "PM-x", "sin-files"),
            ("C", "claude", "sin-pm"),
        ]
    );
}

#[test]
fn a_stuck_ticket_opens_one_obligation_that_reminds_and_closes_when_unstuck() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(CUANDO).expect("epoch");
    let vigentes = de_lanzables(
        &[fila("B", Some("PM-x"), Some("sin archivos declarados"))],
        "claude",
    );

    let abiertas = abrir(&base, inbox, &vigentes, "claude", t0, CUANDO).expect("open");
    assert_eq!(abiertas.len(), 1, "{abiertas:?}");
    // A second pass with the same condition opens nothing more.
    assert!(abrir(&base, inbox, &vigentes, "claude", t0 + 60, CUANDO)
        .expect("again")
        .is_empty());
    let recibidos = textos(inbox, "PM-x");
    assert_eq!(recibidos.len(), 1);
    assert!(
        recibidos[0].starts_with("[encargo] B: no se puede lanzar"),
        "{recibidos:?}"
    );

    // T1e reminds it after one term.
    pasar(&base, inbox, t0 + PLAZO_SECS, &Tecnica, &|_: &str| false).expect("pass");
    assert_eq!(textos(inbox, "PM-x").len(), 2, "no reminder");

    // Files added: the condition is gone and the obligation closes.
    let cerradas = resolver(&base, &[], CUANDO).expect("resolve");
    assert_eq!(cerradas.len(), 1, "{cerradas:?}");
    assert!(relay_log::encargos::abiertos(&base)
        .expect("rows")
        .is_empty());
}

#[test]
fn a_pm_answer_silences_the_ticket_for_a_day() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(CUANDO).expect("epoch");
    let vigentes = de_lanzables(&[fila("A", Some("PM-x"), None)], "claude");
    abrir(&base, inbox, &vigentes, "claude", t0, CUANDO).expect("open");
    let id = relay_log::encargos::abiertos(&base).expect("rows")[0]
        .id
        .clone();
    relay_log::encargos::cerrar(&base, "PM-x", &id, "respuesta M-9 en claude", CUANDO)
        .expect("close");

    assert!(abrir(&base, inbox, &vigentes, "claude", t0 + 3600, CUANDO)
        .expect("silenced")
        .is_empty());
    assert_eq!(
        abrir(
            &base,
            inbox,
            &vigentes,
            "claude",
            t0 + 25 * 3600,
            "2026-12-09 16:04 +0000"
        )
        .expect("reopen")
        .len(),
        1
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
    let trabados = bloqueados(&base, "claude").expect("blocked");
    assert_eq!(trabados.len(), 1, "{trabados:?}");
    assert_eq!(
        (trabados[0].ticket.as_str(), trabados[0].clase),
        ("R", "bloqueado")
    );
    assert!(trabados[0].accion.contains("R--PM-x--1"));
}
