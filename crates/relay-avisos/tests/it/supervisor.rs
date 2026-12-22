//! VIGIA-SUPERVISOR: an escalation's ladder has one rung before the owner,
//! the supervisor itself, and the owner hears at its term whatever the
//! supervisor's life (ESTADO-POR-HOOKS); only a proven-dead supervisor
//! (`Terminada`) hands the owner the escalation at once, with its own text.
//! One `[al-dueño]` per escalation, never repeated by later passes.
#![allow(clippy::expect_used)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use relay_avisos::compromiso::{Supervisor, VidaSupervisor};
use relay_avisos::drenar::{entregar_avisos, pasar, Ejecutor};
use relay_notify::mailbox::Mailbox;

const T0: i64 = 1_800_000_000;
const PEDIDO: &str = "P-1";
const PLAZO: i64 = 30 * 60;

struct Doble {
    vida: VidaSupervisor,
    dueno_secs: i64,
    despiertos: RefCell<Vec<String>>,
}

impl Doble {
    fn new(vida: VidaSupervisor, dueno_secs: i64) -> Self {
        Self {
            vida,
            dueno_secs,
            despiertos: RefCell::default(),
        }
    }
}

impl Ejecutor for Doble {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "po").then(|| "PO".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, buzon: &str) {
        self.despiertos.borrow_mut().push(buzon.to_string());
    }
    fn dueno(&self) -> Option<String> {
        Some("dueno".to_string())
    }
    fn supervisor(&self) -> Supervisor {
        Supervisor {
            dueno_secs: self.dueno_secs,
            vida: self.vida,
        }
    }
}

fn mundo() -> (tempfile::TempDir, rusqlite::Connection, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox dir");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("eventos.db");
    // The drainer needs the order's projection to resolve its branch.
    let pedido = relay_core::estado::Pedido::nuevo(
        relay_core::ids::PedidoId::nuevo(PEDIDO).expect("id"),
        relay_core::ids::Ticket::nuevo("T-1").expect("ticket"),
        format!("dev/{PEDIDO}--PM-x"),
    );
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES(?1, ?2, ?3)",
        rusqlite::params![
            PEDIDO,
            serde_json::to_string(&pedido).expect("pedido json"),
            "2026-12-20 00:00 +0000"
        ],
    )
    .expect("seed");
    (tmp, base, inbox)
}

/// One undelivered `Escalated` outbox row, as `Efecto::Escalar` writes it.
fn aviso_escalado(base: &rusqlite::Connection) {
    aviso_escalado_de(base, "gate_red");
}

/// A further `Escalated` on the same order, with its own key.
fn aviso_escalado_de(base: &rusqlite::Connection, clase: &str) {
    let cuerpo = serde_json::json!({
        "pedido": PEDIDO, "tipo": "Escalated", "clase": clase
    })
    .to_string();
    base.execute(
        "INSERT OR IGNORE INTO outbox(clave, destinatario, cuerpo, entregado_ts)
         VALUES(?1, 'po', ?2, NULL)",
        rusqlite::params![format!("{PEDIDO}:escalar:{clase}"), cuerpo],
    )
    .expect("outbox row");
}

fn textos(inbox: &Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

fn pasa(
    base: &rusqlite::Connection,
    inbox: &Path,
    ahora: i64,
    doble: &Doble,
) -> relay_avisos::Reporte {
    pasar(base, inbox, ahora, doble, &|_: &str| false).expect("pass")
}

/// (b) + (d): with a live supervisor the owner hears only after the
/// configured term, and exactly once per escalation.
#[test]
fn a_live_supervisor_defers_the_owner_to_its_term_once() {
    let (_tmp, base, inbox) = mundo();
    aviso_escalado(&base);
    let doble = Doble::new(VidaSupervisor::Viva, 10 * 60);
    pasa(&base, &inbox, T0, &doble);
    assert_eq!(
        textos(&inbox, "PO").len(),
        1,
        "the escalation reaches the supervisor"
    );
    assert!(textos(&inbox, "dueno").is_empty(), "nothing due yet");
    pasa(&base, &inbox, T0 + 10 * 60 - 1, &doble);
    assert!(
        textos(&inbox, "dueno").is_empty(),
        "the owner is not told before the term"
    );
    pasa(&base, &inbox, T0 + 10 * 60, &doble);
    let dueno = textos(&inbox, "dueno");
    assert_eq!(dueno.len(), 1, "one owner notice at the term: {dueno:?}");
    assert!(dueno[0].starts_with("[al-dueño]"), "{}", dueno[0]);
    assert!(doble.despiertos.borrow().iter().any(|b| b == "dueno"));
    // Later passes inside the same escalation never repeat it.
    for ahora in [
        T0 + 10 * 60 + 1,
        T0 + 10 * 60 + PLAZO,
        T0 + 10 * 60 + PLAZO + 1,
    ] {
        pasa(&base, &inbox, ahora, &doble);
    }
    assert_eq!(
        textos(&inbox, "dueno").len(),
        1,
        "one owner notice per escalation"
    );
    assert!(
        !textos(&inbox, "PO").concat().contains("[bloqueo]"),
        "no technical rung: the supervisor is never pushed as one"
    );
}

/// (c) A supervisor whose session ended is not waited for: the owner hears
/// on the same pass, with the "no process" text (not an overdue blame), the
/// commitment expires now, and the decision still lands in the durable PO
/// mailbox (a new PO session reads it).
#[test]
fn a_terminated_supervisor_hands_the_owner_the_escalation_at_once() {
    let (_tmp, base, inbox) = mundo();
    aviso_escalado(&base);
    let doble = Doble::new(VidaSupervisor::Terminada, 10 * 60);
    // Only the outbox delivery: the commitment it opens is what the ladder
    // then re-schedules, so its due instant is read before the ladder runs.
    entregar_avisos(&base, &inbox, T0, &doble).expect("delivery");
    let po = textos(&inbox, "PO");
    assert_eq!(po.len(), 1, "the decision is written: {po:?}");
    assert!(po[0].contains("[decisión]"), "{}", po[0]);
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(T0),
        "the commitment expires now, not at the owner term"
    );
    pasa(&base, &inbox, T0, &doble);
    let dueno = textos(&inbox, "dueno");
    assert_eq!(dueno.len(), 1, "the owner hears at once: {dueno:?}");
    assert!(
        dueno[0].starts_with("[al-dueño] supervisor sin proceso"),
        "{}",
        dueno[0]
    );
    assert!(
        !dueno[0].contains("obligación vencida"),
        "a dead supervisor is not an overdue holder: {}",
        dueno[0]
    );
}

/// A supervisor nobody can observe is not a dead one: it waits the owner
/// term exactly like a live supervisor, and only then does the owner hear.
#[test]
fn an_unverifiable_supervisor_waits_the_owner_term_like_a_live_one() {
    let (_tmp, base, inbox) = mundo();
    aviso_escalado(&base);
    let doble = Doble::new(VidaSupervisor::NoVerificable, 10 * 60);
    pasa(&base, &inbox, T0, &doble);
    assert_eq!(
        textos(&inbox, "PO").len(),
        1,
        "the decision still reaches the supervisor's mailbox"
    );
    assert!(textos(&inbox, "dueno").is_empty(), "not at once");
    pasa(&base, &inbox, T0 + 10 * 60 - 1, &doble);
    assert!(
        textos(&inbox, "dueno").is_empty(),
        "the owner is not told before the term"
    );
    pasa(&base, &inbox, T0 + 10 * 60, &doble);
    let dueno = textos(&inbox, "dueno");
    assert_eq!(dueno.len(), 1, "one owner notice at the term: {dueno:?}");
    assert!(dueno[0].starts_with("[al-dueño]"), "{}", dueno[0]);
    pasa(&base, &inbox, T0 + 10 * 60 + 1, &doble);
    assert_eq!(
        textos(&inbox, "dueno").len(),
        1,
        "one owner notice per escalation"
    );
}

/// A second `Escalated` on the same order with a now-dead supervisor must
/// not inherit the first row's due instant: the term applies to the existing
/// row too, so the owner hears on the same pass.
#[test]
fn a_second_escalated_with_a_terminated_supervisor_expires_now() {
    let (_tmp, base, inbox) = mundo();
    aviso_escalado(&base);
    let viva = Doble::new(VidaSupervisor::Viva, 10 * 60);
    pasa(&base, &inbox, T0, &viva);
    assert!(textos(&inbox, "dueno").is_empty(), "not due yet");
    aviso_escalado_de(&base, "gate_test");
    let terminada = Doble::new(VidaSupervisor::Terminada, 10 * 60);
    pasa(&base, &inbox, T0 + 1, &terminada);
    let dueno = textos(&inbox, "dueno");
    assert_eq!(
        dueno.len(),
        1,
        "the second escalation expires at once: {dueno:?}"
    );
    assert!(
        dueno[0].starts_with("[al-dueño] supervisor sin proceso"),
        "{}",
        dueno[0]
    );
    assert_eq!(
        textos(&inbox, "PO").len(),
        2,
        "each escalation still writes its decision to the durable mailbox"
    );
}

/// VIGIA-SUPERVISOR: when the supervisor dies after its overdue notice, the
/// dead-supervisor notice is not swallowed as a duplicate: each cause has
/// its own key in the owner's mailbox.
#[test]
fn a_dead_supervisor_notice_is_not_swallowed_by_the_earlier_overdue_one() {
    let (_tmp, base, inbox) = mundo();
    aviso_escalado(&base);
    let viva = Doble::new(VidaSupervisor::Viva, 10 * 60);
    pasa(&base, &inbox, T0, &viva);
    pasa(&base, &inbox, T0 + 10 * 60, &viva);
    let vencida = textos(&inbox, "dueno");
    assert_eq!(vencida.len(), 1, "the overdue notice: {vencida:?}");
    assert!(
        vencida[0].starts_with("[al-dueño] obligación vencida"),
        "{}",
        vencida[0]
    );
    let terminada = Doble::new(VidaSupervisor::Terminada, 10 * 60);
    // The overdue pass re-armed the row a term ahead; the dead notice is
    // read when it is due again.
    pasa(&base, &inbox, T0 + 10 * 60 + 30 * 60, &terminada);
    let avisos = textos(&inbox, "dueno");
    assert_eq!(
        avisos.len(),
        2,
        "the dead-supervisor notice is not a duplicate: {avisos:?}"
    );
    assert!(
        avisos
            .iter()
            .any(|t| t.starts_with("[al-dueño] supervisor sin proceso")),
        "{avisos:?}"
    );
}
