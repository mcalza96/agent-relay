//! COMPROMISO C4: `siguiente` derives one action from merged producer
//! facts, producers ensure (never duplicate) the object's commitment, and
//! the pass pushes that single action.
#![allow(clippy::expect_used)]

use std::collections::HashMap;
use std::path::Path;

use relay_avisos::compromiso::PLAZO_SECS;
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_avisos::evidencia::{Sesiones, Turno};
use relay_avisos::siguiente::{
    hechos_de, huella, siguiente, texto, Accion, DevIdlePush, FinishedDev, Hechos, QuietPr, Stuck,
};
use relay_avisos::terminados::{pasar_terminados, Buzones};
use relay_avisos::trabados::{abrir, bloqueados};
use relay_core::epoch_of;
use relay_harness::sesion::Estado;
use relay_notify::mailbox::Mailbox;

const CUANDO: &str = "2026-12-08 15:04 +0000";

fn finished() -> FinishedDev {
    FinishedDev {
        name: "B".to_string(),
        phrase: "terminó sin entregar".to_string(),
        evidence: "sin commits (sesión muerta sin commits observables)".to_string(),
        session: "ses_1".to_string(),
        reported: false,
        last_message: "sin mensaje".to_string(),
        hanging_note: String::new(),
    }
}

#[test]
fn siguiente_maps_each_fact_to_its_action() {
    let ticket = Some("ticket:B");
    assert_eq!(
        siguiente(
            ticket,
            &Hechos {
                stuck: Some(Stuck::NoPmOwner),
                ..Hechos::default()
            }
        ),
        Accion::NoPmOwner {
            ticket: "B".to_string()
        }
    );
    assert_eq!(
        siguiente(
            ticket,
            &Hechos {
                stuck: Some(Stuck::Launchable),
                ..Hechos::default()
            }
        ),
        Accion::Launchable {
            ticket: "B".to_string()
        }
    );
    assert_eq!(
        siguiente(
            ticket,
            &Hechos {
                stuck: Some(Stuck::BlockedLaunch("B--PM-x--1 (instala)".to_string())),
                ..Hechos::default()
            }
        ),
        Accion::BlockedLaunch {
            ticket: "B".to_string(),
            detail: "B--PM-x--1 (instala)".to_string(),
        }
    );
    assert_eq!(
        siguiente(
            ticket,
            &Hechos {
                finished_dev: Some(finished()),
                ..Hechos::default()
            }
        ),
        Accion::DevFinished {
            finished: finished()
        }
    );
    assert_eq!(
        siguiente(
            Some("pr:5@h2"),
            &Hechos {
                quiet_pr: Some(QuietPr {
                    pr: 5,
                    head: "h2".to_string(),
                    ticket: "B".to_string(),
                    request_id: "B--PM-x--1".to_string(),
                    step: "gate-rojo".to_string(),
                    quiet_minutes: 5.0,
                }),
                ..Hechos::default()
            }
        ),
        Accion::QuietPr(QuietPr {
            pr: 5,
            head: "h2".to_string(),
            ticket: "B".to_string(),
            request_id: "B--PM-x--1".to_string(),
            step: "gate-rojo".to_string(),
            quiet_minutes: 5.0,
        })
    );
    assert_eq!(
        siguiente(ticket, &Hechos::default()),
        Accion::TicketOwed {
            ticket: "B".to_string()
        }
    );
    assert_eq!(siguiente(Some("pr:5"), &Hechos::default()), Accion::PrOwed);
    assert_eq!(siguiente(None, &Hechos::default()), Accion::Question);
}

#[test]
fn siguiente_priority_is_alarm_then_stuck_pm_facts_then_finished_dev() {
    let hechos = Hechos {
        stuck: Some(Stuck::NoPmOwner),
        finished_dev: Some(finished()),
        quiet_pr: Some(QuietPr {
            pr: 5,
            head: "h2".to_string(),
            ticket: "B".to_string(),
            request_id: "B--PM-x--1".to_string(),
            step: "gate-rojo".to_string(),
            quiet_minutes: 5.0,
        }),
        alarm: Some("[bloqueo] #5 merge rojo".to_string()),
        ..Hechos::default()
    };
    assert_eq!(
        siguiente(Some("ticket:B"), &hechos),
        Accion::Alarm("[bloqueo] #5 merge rojo".to_string()),
        "the alarm's own text wins"
    );
    let sin_alarma = Hechos {
        alarm: None,
        ..hechos.clone()
    };
    assert_eq!(
        siguiente(Some("ticket:B"), &sin_alarma),
        Accion::NoPmOwner {
            ticket: "B".to_string()
        },
        "a stuck fact the PM can act on beats the finished dev"
    );
    let solo_dev = Hechos {
        stuck: None,
        ..sin_alarma
    };
    assert!(
        matches!(
            siguiente(Some("ticket:B"), &solo_dev),
            Accion::DevFinished { .. }
        ),
        "the finished dev beats the quiet PR"
    );
    let con_dev_idle = Hechos {
        dev_idle_push: Some(DevIdlePush { done: 1, of: 2 }),
        ..solo_dev
    };
    assert_eq!(
        siguiente(Some("ticket:B"), &con_dev_idle),
        Accion::DevIdlePush {
            ticket: "B".to_string(),
            done: 1,
            of: 2,
        },
        "the dev rung's own push wins on a dev holder"
    );
}

#[test]
fn texto_renders_the_action_the_producers_used_to_word() {
    let fila =
        relay_avisos::siguiente::fila_sintetica("PM-x", "lanzables", CUANDO, Some("ticket:B"));
    let faltan = texto(
        &siguiente(
            Some("ticket:B"),
            &Hechos {
                stuck: Some(Stuck::NoPmOwner),
                ..Hechos::default()
            },
        ),
        &fila,
        "inbox",
        "claude",
    );
    assert!(
        faltan.starts_with("[encargo] B: no tiene PM dueño"),
        "{faltan}"
    );
    assert!(faltan.contains("relay status reasignar"), "{faltan}");

    let quieta = texto(
        &siguiente(
            Some("pr:5@h2"),
            &Hechos {
                quiet_pr: Some(QuietPr {
                    pr: 5,
                    head: "h2".to_string(),
                    ticket: "B".to_string(),
                    request_id: "B--PM-x--1".to_string(),
                    step: "gate-rojo".to_string(),
                    quiet_minutes: 5.0,
                }),
                ..Hechos::default()
            },
        ),
        &fila,
        "inbox",
        "claude",
    );
    assert!(quieta.contains("--objeto pr:5"), "{quieta}");
    assert!(quieta.contains("gate en rojo"), "{quieta}");
    assert!(quieta.contains("5 min"), "{quieta}");

    let dev = texto(
        &siguiente(
            Some("ticket:B"),
            &Hechos {
                dev_idle_push: Some(DevIdlePush { done: 1, of: 2 }),
                ..Hechos::default()
            },
        ),
        &fila,
        "inbox",
        "claude",
    );
    assert!(dev.contains("Tu turno terminó sin entregar B"), "{dev}");
    assert!(dev.contains("Reanudación 1 de 2"), "{dev}");
}

#[test]
fn waiting_gate_is_a_quiet_wait_like_a_dependency() {
    let hechos = Hechos {
        espera_gate: Some("G-3926".to_string()),
        ..Hechos::default()
    };
    assert!(!hechos.vacio());
    assert_eq!(
        siguiente(Some("ticket:B"), &hechos),
        Accion::WaitingGate {
            ticket: "B".to_string(),
            gate: "G-3926".to_string(),
        }
    );
    let fila =
        relay_avisos::siguiente::fila_sintetica("PM-x", "lanzador", CUANDO, Some("ticket:B"));
    let texto = texto(
        &siguiente(Some("ticket:B"), &hechos),
        &fila,
        "inbox",
        "claude",
    );
    assert!(texto.contains("espera el gate G-3926"), "{texto}");
    assert!(!texto.contains("sigue sin integrarse"), "{texto}");
    // The fact merges and old rows still parse without it.
    let mut base = Hechos::default();
    base.merge(&hechos);
    assert_eq!(base.espera_gate.as_deref(), Some("G-3926"));
    let viejos: Hechos = serde_json::from_str(r#"{"stuck":"Launchable"}"#).expect("old facts");
    assert!(viejos.espera_gate.is_none());
}

#[test]
fn huella_is_object_action_and_state() {
    let accion = Accion::TicketOwed {
        ticket: "B".to_string(),
    };
    let a = huella(Some("ticket:B"), &accion, "7|2026-12-08 15:04 +0000");
    assert_eq!(
        a,
        huella(Some("ticket:B"), &accion, "7|2026-12-08 15:04 +0000")
    );
    assert_ne!(
        a,
        huella(Some("ticket:B"), &accion, "8|2026-12-08 15:04 +0000"),
        "progress (a new watermark) changes the fingerprint"
    );
    assert_ne!(
        a,
        huella(
            Some("ticket:B"),
            &Accion::NoPmOwner {
                ticket: "B".to_string()
            },
            "7|2026-12-08 15:04 +0000"
        ),
        "a new action changes the fingerprint"
    );
    assert_ne!(
        a,
        huella(Some("ticket:C"), &accion, "7|2026-12-08 15:04 +0000"),
        "another object changes the fingerprint"
    );
}

struct Tecnica;

impl Ejecutor for Tecnica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        (rol == "tecnica" || rol == "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

#[derive(Default)]
struct SesionesFalsas {
    estados: HashMap<String, Estado>,
}

impl Sesiones for SesionesFalsas {
    fn estado(&self, sesion: &str) -> Option<Estado> {
        self.estados.get(sesion).copied()
    }
    fn turno(&self, sesion: &str) -> Turno {
        let _ = sesion;
        Turno::default()
    }
    fn commits(&self, _sesion: &str) -> Vec<String> {
        Vec::new()
    }
    fn trabajo(&self, _sesion: &str) -> Option<(String, i64)> {
        None
    }
}

fn textos(inbox: &Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTRO_HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// One delivery of `pedido` at `head` through the live path: pending,
/// launched, then in-gate, so the projection stands `Entregado` with an
/// `Entregado` event carrying the head.
fn recibo_entregado(inbox: &Path, pedido: &str, ticket: &str, head: &str, n: usize) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str, commit: &str| {
        serde_json::json!({
            "ticket": ticket, "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses_1",
            "status": status, "commit": commit, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    for (i, (status, commit)) in [("pending", BASE), ("lanzado", BASE), ("en_gate", head)]
        .into_iter()
        .enumerate()
    {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &cuerpo(status, commit),
            "2026-12-12T00:00:00Z",
            "test",
            &format!("e-{n}-{i}"),
        )
        .expect("receipt write");
    }
}

/// One delivery of `pedido` landed as an open PR: pending, launched,
/// in-gate, verified, then registered with its PR number, so the
/// projection stands `PrAbierta` — the state that waits on the PO's
/// signature (EMPUJE-ESPERA-PO).
fn recibo_pr_abierta(inbox: &Path, pedido: &str, ticket: &str, head: &str, n: usize) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str, commit: &str, pr: Option<u64>| {
        let mut v = serde_json::json!({
            "ticket": ticket, "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses_1",
            "status": status, "commit": commit, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        });
        if let Some(pr) = pr {
            v["pr"] = serde_json::json!(pr);
        }
        v
    };
    for (i, (status, commit, pr)) in [
        ("pending", BASE, None),
        ("lanzado", BASE, None),
        ("en_gate", head, None),
        ("verified", head, None),
        ("registrado", head, Some(7)),
    ]
    .into_iter()
    .enumerate()
    {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &cuerpo(status, commit, pr),
            "2026-12-12T00:00:00Z",
            "test",
            &format!("p-{n}-{i}"),
        )
        .expect("receipt write");
    }
}

/// One launched attempt with no delivery event yet: pending then launched.
/// The delivery lane enqueues the gate without writing a receipt, so this is
/// what the store shows while the gate holds the delivery
/// (ALARMA-TABLERO-VE-GATE).
fn recibo_lanzado(inbox: &Path, pedido: &str, ticket: &str, n: usize) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str| {
        serde_json::json!({
            "ticket": ticket, "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses_1",
            "status": status, "commit": BASE, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    for (i, status) in ["pending", "lanzado"].into_iter().enumerate() {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &cuerpo(status),
            "2026-12-12T00:00:00Z",
            "test",
            &format!("l-{n}-{i}"),
        )
        .expect("receipt write");
    }
}

/// Gate queue rows under the inbox, as the drain pass reads them.
fn cola_gate(inbox: &Path, filas: &[serde_json::Value]) {
    let dir = inbox.join(".sesiones");
    std::fs::create_dir_all(&dir).expect("sesiones");
    let mut texto = String::new();
    for fila in filas {
        texto.push_str(&serde_json::to_string(fila).expect("row"));
        texto.push('\n');
    }
    std::fs::write(dir.join("gate-cola.jsonl"), texto).expect("gate queue");
}

fn fila_gate(id: &str, estado: &str, ticket: &str, pedido: &str, sha: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id, "seq": 3926, "proyecto": "p", "tipo": "entrega",
        "estado": estado, "encolado_ts": 0.0, "sha": sha,
        "ticket": ticket, "request_id": pedido,
    })
}

fn abrir_ticket_t(inbox: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "lanzador",
        CUANDO,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
}

fn pasa_t(inbox: &Path, t: i64) -> relay_avisos::drenar::Reporte {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    pasar(&base, inbox, t, &Tecnica, &|_: &str| false).expect("pass")
}

fn abierto_t(inbox: &Path) -> relay_log::compromiso::Encargo {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "the commitment stays open: {filas:?}");
    filas.into_iter().next().expect("row")
}

#[test]
fn gate_encolado_quiets_the_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate("G-3926", "encolado", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    pasa_t(inbox, t0 + 3 * PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    let reporte = pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "reminded a ticket waiting in the gate"
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated a ticket waiting in the gate"
    );
    assert_eq!(reporte.escalados, 0, "{reporte:?}");
}

/// `vence_ts` of the open commitment (`para`, `id`) in the store.
fn vence_ts(inbox: &Path, para: &str, id: &str) -> Option<i64> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    base.query_row(
        "SELECT vence_ts FROM compromiso WHERE para = ?1 AND id = ?2",
        [para, id],
        |f| f.get(0),
    )
    .expect("row")
}

fn pasa_acotada_t(inbox: &Path, t: i64, tickets: &[&str]) -> relay_avisos::drenar::Reporte {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let tickets: std::collections::BTreeSet<String> =
        tickets.iter().map(|t| t.to_string()).collect();
    relay_avisos::drenar::pasar_acotado(&base, inbox, t, &Tecnica, &|_: &str| false, &tickets)
        .expect("scoped pass")
}

/// VENCIMIENTO-ACOTADO: a commitment waiting on the gate keeps the normal
/// term clock, not a 60 s polling re-arm — ten simulated minutes after a
/// due pass the row is not due again.
#[test]
fn waiting_gate_keeps_the_normal_term_clock() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate("G-3926", "encolado", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let debido = t0 + 2 * PLAZO_SECS;
    pasa_t(inbox, debido);
    assert_eq!(
        vence_ts(inbox, "PM-x", "M-9"),
        Some(debido + PLAZO_SECS),
        "a standing gate wait re-arms a full term out, never seconds"
    );
    assert!(
        vence_ts(inbox, "PM-x", "M-9").expect("due") > debido + 600,
        "ten minutes later the commitment is not due again"
    );
}

/// VENCIMIENTO-ACOTADO: the gate verdict is the wait's ending event; the
/// scoped pass for the ticket syncs it at once, far before the term.
#[test]
fn scoped_pass_changes_the_commitment_when_the_gate_event_arrives() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate("G-3926", "encolado", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");
    pasa_t(inbox, t0 + PLAZO_SECS);
    pasa_t(inbox, t0 + 3 * PLAZO_SECS);
    assert_eq!(
        hechos_de(&abierto_t(inbox)).espera_gate.as_deref(),
        Some("G-3926"),
        "the wait stands"
    );

    cola_gate(
        inbox,
        &[fila_gate("G-3926", "verde", "T", "T--PM-x--1", HEAD)],
    );
    let evento = t0 + 3 * PLAZO_SECS + 300;
    let reporte = pasa_acotada_t(inbox, evento, &["T"]);
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("espera-gate soltado")),
        "the scoped pass released the wait: {:?}",
        reporte.lineas
    );
    let e = abierto_t(inbox);
    assert!(
        hechos_de(&e).espera_gate.is_none(),
        "the wait fact cleared on the scoped pass"
    );
    assert_eq!(
        vence_ts(inbox, "PM-x", "M-9"),
        Some(evento + PLAZO_SECS),
        "the change restarts the normal term clock"
    );
}

/// VENCIMIENTO-ACOTADO: a scoped pass walks only its tickets; another
/// ticket's due commitment is not even re-armed.
#[test]
fn scoped_pass_does_not_walk_other_tickets() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    {
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
        relay_log::compromiso::abrir(
            &base,
            "PM-x",
            "M-10",
            "lanzador",
            CUANDO,
            Some("ticket:U"),
            1,
        )
        .expect("open other ticket");
    }
    let antes = vence_ts(inbox, "PM-x", "M-10");
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_acotada_t(inbox, t0 + PLAZO_SECS, &["T"]);
    assert_eq!(
        vence_ts(inbox, "PM-x", "M-10"),
        antes,
        "the other ticket's commitment was not walked"
    );
    assert!(
        vence_ts(inbox, "PM-x", "M-10").expect("due") <= t0 + PLAZO_SECS,
        "still due for its own pass"
    );
}

/// VENCIMIENTO-ACOTADO (review round 1): a due row asked by a dev
/// (`de` = dev-T, `para` = PM-x, object `ticket:T`) is in the scope its
/// object names even though `ticket_de`/`por_resultado` answers None for
/// it: one scoped look terminates, re-arms the row a term out, and the
/// following event (the delivery) is still attended on the next look.
#[test]
fn scoped_pass_looks_at_and_rearms_a_dev_asked_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    recibo_lanzado(inbox, "T--PM-x--1", "T", 0);
    {
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
        relay_log::compromiso::abrir(
            &base,
            "PM-x",
            "M-7",
            "dev-T",
            CUANDO,
            Some("ticket:T"),
            relay_log::compromiso::PLAZO_SECS,
        )
        .expect("open dev-asked commitment");
    }
    let t0 = epoch_of(CUANDO).expect("epoch");
    let debido = t0 + PLAZO_SECS;

    pasa_acotada_t(inbox, debido, &["T"]);
    assert_eq!(
        vence_ts(inbox, "PM-x", "M-7"),
        Some(debido + PLAZO_SECS),
        "the dev-asked due row was looked at and re-armed, not skipped"
    );
    assert_eq!(
        relay_log::compromiso::vencido_objeto(
            &relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db"),
            debido
        )
        .expect("query"),
        None,
        "no due commitment remains for the motor to spin on"
    );

    // The following event is attended: the delivery closes the row.
    {
        const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
        let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
        let id = relay_core::ids::PedidoId::nuevo("T--PM-x--1").expect("pedido id");
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &serde_json::json!({
                "ticket": "T", "branch": "dev/T--PM-x--1",
                "base": BASE, "intento": "I-1", "session": "ses_1",
                "status": "en_gate", "commit": HEAD, "por": "test",
                "_ruta": inbox.join(".lanzar/T--PM-x--1.delivery").to_string_lossy(),
            }),
            "2026-12-12T00:00:00Z",
            "test",
            "e-9-0",
        )
        .expect("receipt write");
    }
    pasa_acotada_t(inbox, debido + PLAZO_SECS, &["T"]);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    assert!(
        relay_log::compromiso::abiertos(&base)
            .expect("rows")
            .is_empty(),
        "the delivered ticket's dev-asked commitment closed on the scoped pass"
    );
}

/// VENCIMIENTO-ACOTADO point 4 (round 6): the scoped pass over a row that
/// is not due yet syncs its PO-wait fact but sends nothing to the PO; the
/// same row, once due, escalates exactly once. When the PO is told does
/// not move — only the due row escalates.
#[test]
fn scoped_pass_syncs_a_po_wait_without_escalating_until_due() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_pr_abierta(inbox, "T--PM-x--1", "T", HEAD, 0);
    let t0 = epoch_of(CUANDO).expect("epoch");

    // Not due yet: the scoped sync records the wait fact, sends nothing.
    pasa_acotada_t(inbox, t0 + 300, &["T"]);
    assert!(
        textos(inbox, "claude").is_empty(),
        "the PO was told before the term ran out"
    );
    assert!(
        hechos_de(&abierto_t(inbox)).waiting_po.is_some(),
        "the wait fact synced on the scoped pass"
    );

    // Due: exactly one message to the PO.
    let debido = vence_ts(inbox, "PM-x", "M-9").expect("due stamp");
    pasa_acotada_t(inbox, debido, &["T"]);
    let po = textos(inbox, "claude");
    assert_eq!(po.len(), 1, "one PO notice at the term: {po:?}");
    assert!(po[0].contains("[encargo]"), "{po:?}");
}

#[test]
fn gate_live_row_quiets_a_ticket_without_an_entregado_event() {
    for estado in ["encolado", "corriendo"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let inbox = tmp.path();
        // Launched and delivered to the gate, but the delivery lane wrote no
        // receipt: the store shows only the launch (ALARMA-TABLERO-VE-GATE).
        recibo_lanzado(inbox, "T--PM-x--1", "T", 0);
        abrir_ticket_t(inbox);
        cola_gate(
            inbox,
            &[fila_gate("G-4063", estado, "T", "T--PM-x--1", HEAD)],
        );
        let t0 = epoch_of(CUANDO).expect("epoch");

        pasa_t(inbox, t0 + PLAZO_SECS);
        pasa_t(inbox, t0 + 3 * PLAZO_SECS);
        let e = abierto_t(inbox);
        let quieto = epoch_of(e.quieto_desde()).expect("epoch");

        let reporte = pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
        assert!(
            textos(inbox, "PM-x").is_empty(),
            "reminded a ticket whose delivery waits in the gate ({estado})"
        );
        assert!(
            textos(inbox, "claude").is_empty(),
            "escalated a ticket whose delivery waits in the gate ({estado})"
        );
        assert_eq!(reporte.escalados, 0, "{reporte:?} ({estado})");
    }
}

#[test]
fn ticket_without_a_gate_row_still_escalates() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    recibo_lanzado(inbox, "T--PM-x--1", "T", 0);
    abrir_ticket_t(inbox);
    let t0 = epoch_of(CUANDO).expect("epoch");

    let reporte = pasa_t(inbox, t0 + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    let tecnica = textos(inbox, "claude");
    assert!(
        pm.iter().any(|t| t.contains("sigue sin integrarse")),
        "a launched ticket with no gate must still remind: {pm:?}"
    );
    assert!(
        tecnica.iter().any(|t| t.contains("no mueve el ticket T")),
        "a launched ticket with no gate must still escalate: {tecnica:?}"
    );
    assert!(reporte.escalados > 0, "{reporte:?}");
}

#[test]
fn gate_verdict_after_launch_restarts_the_clock_without_an_entregado_event() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    recibo_lanzado(inbox, "T--PM-x--1", "T", 0);
    abrir_ticket_t(inbox);
    cola_gate(
        inbox,
        &[fila_gate("G-4063", "corriendo", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    // The gate leaves its verdict: the wait clears and that is progress, so
    // the clock runs again instead of firing at once.
    let t1 = quieto + 4 * PLAZO_SECS + 120;
    cola_gate(inbox, &[fila_gate("G-4063", "ok", "T", "T--PM-x--1", HEAD)]);
    pasa_t(inbox, t1);
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "fired right after the verdict"
    );
    let e = abierto_t(inbox);
    let nuevo = epoch_of(e.quieto_desde()).expect("epoch");
    assert!(nuevo > quieto, "the clock did not restart: {e:?}");
}

#[test]
fn gate_row_closed_green_escalates_as_today() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(inbox, &[fila_gate("G-3926", "ok", "T", "T--PM-x--1", HEAD)]);
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    let reporte = pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "closed gate row must remind as today: {pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
    assert!(reporte.escalados > 0, "{reporte:?}");
}

#[test]
fn gate_row_closed_red_returns_to_today() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate("G-3926", "rojo", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    let reporte = pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "closed red row must remind as today: {pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
    assert!(reporte.escalados > 0, "{reporte:?}");
}

#[test]
fn gate_live_states_quiet_the_ticket() {
    for estado in ["encolado", "corriendo", "espera", "esperando"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let inbox = tmp.path();
        abrir_ticket_t(inbox);
        recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
        cola_gate(
            inbox,
            &[fila_gate("G-3926", estado, "T", "T--PM-x--1", HEAD)],
        );
        let t0 = epoch_of(CUANDO).expect("epoch");

        pasa_t(inbox, t0 + PLAZO_SECS);
        pasa_t(inbox, t0 + 3 * PLAZO_SECS);
        let e = abierto_t(inbox);
        let quieto = epoch_of(e.quieto_desde()).expect("epoch");

        let reporte = pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
        assert!(
            textos(inbox, "PM-x").is_empty(),
            "reminded a ticket with gate row {estado}"
        );
        assert!(
            textos(inbox, "claude").is_empty(),
            "escalated a ticket with gate row {estado}"
        );
        assert_eq!(reporte.escalados, 0, "{reporte:?} ({estado})");
    }
}

#[test]
fn gate_row_finished_restarts_the_quiet_clock() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate("G-3926", "encolado", "T", "T--PM-x--1", HEAD)],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    pasa_t(inbox, t0 + 3 * PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    // Past the old deadline the gate wait stays quiet.
    pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    assert!(textos(inbox, "PM-x").is_empty(), "reminded while waiting");
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated while waiting"
    );

    // The row finishes: clearing the fact is progress, so the quiet clock
    // runs again instead of firing at once. VENCIMIENTO-ACOTADO: the
    // finish is seen on the ticket's event-scoped pass, not by polling
    // the row every minute until it is due again.
    let t1 = quieto + 4 * PLAZO_SECS + 120;
    cola_gate(inbox, &[fila_gate("G-3926", "ok", "T", "T--PM-x--1", HEAD)]);
    let _ = pasa_acotada_t(inbox, t1, &["T"]);
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "fired right after the row closed"
    );
    let e = abierto_t(inbox);
    let nuevo = epoch_of(e.quieto_desde()).expect("epoch");
    assert!(nuevo > quieto, "the clock did not restart: {e:?}");

    let reporte = pasa_t(inbox, nuevo + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "finished row must remind as today: {pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
    assert!(reporte.escalados > 0, "{reporte:?}");
}

#[test]
fn gate_row_other_head_does_not_silence() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate(
            "G-3926",
            "encolado",
            "T",
            "T--PM-x--1",
            OTRO_HEAD,
        )],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "another head must not silence: {pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
}

#[test]
fn gate_row_other_ticket_does_not_silence() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_ticket_t(inbox);
    recibo_entregado(inbox, "T--PM-x--1", "T", HEAD, 0);
    cola_gate(
        inbox,
        &[fila_gate(
            "G-3926",
            "encolado",
            "OTRO",
            "OTRO--PM-x--1",
            HEAD,
        )],
    );
    let t0 = epoch_of(CUANDO).expect("epoch");

    pasa_t(inbox, t0 + PLAZO_SECS);
    let e = abierto_t(inbox);
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    pasa_t(inbox, quieto + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "another ticket must not silence: {pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
}

/// Criterion 2: the same ticket stuck and with a finished dev produces ONE
/// commitment (held by the PM) whose merged facts drive one `siguiente`
/// action — never two compromiso.
#[test]
fn stuck_and_finished_dev_ensure_one_commitment_with_one_action() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(CUANDO).expect("epoch");

    // Producer 1 (trabados): the last launch of B was blocked.
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES (?1, ?2, 'h', 's', ?3)",
        rusqlite::params![
            "B--PM-x--1",
            "{\"status\":\"blocked\",\"pm\":\"PM-x\",\"error\":\"instala\"}",
            "2026-12-07T21:54:00Z",
        ],
    )
    .expect("blocked receipt");
    let vigentes = bloqueados(&base, "claude", &|b| b == "PM-x").expect("blocked");
    let lineas = abrir(&base, inbox, &vigentes, "claude", CUANDO, "PO").expect("trabados");
    assert_eq!(lineas.len(), 1, "{lineas:?}");
    assert_eq!(textos(inbox, "PM-x").len(), 1, "the stuck notice went out");

    // Producer 2 (terminados): the dev of B ended without delivering.
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
    std::fs::write(
        inbox.join(".lanzar").join("log"),
        "{\"session\":\"ses_1\",\"pm\":\"PM-x\",\"ticket\":\"B\",\"id\":\"B--PM-x--1\"}\n",
    )
    .expect("launch log");
    let mut sesiones = SesionesFalsas::default();
    sesiones.estados.insert("ses_1".to_string(), Estado::Muerta);
    let ahora_ms = t0 * 1000;
    let mut buzones = Buzones {
        base: &base,
        raiz: inbox,
    };
    let avisos = pasar_terminados(&base, inbox, ahora_ms, &sesiones, &|_| false, &mut buzones);
    assert_eq!(avisos.len(), 1, "{avisos:?}");

    // One commitment, one immediate notice; both facts merged on the row.
    let rows = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(
        rows.len(),
        1,
        "two producers opened two commitments: {rows:?}"
    );
    assert_eq!(rows[0].para, "PM-x");
    assert_eq!(rows[0].objeto.as_deref(), Some("ticket:B"));
    let hechos = rows[0].hechos.clone().expect("merged facts");
    assert!(hechos.contains("BlockedLaunch"), "{hechos}");
    assert!(hechos.contains("finished_dev"), "{hechos}");
    assert_eq!(
        textos(inbox, "PM-x").len(),
        1,
        "the second producer sent no second encargo"
    );

    // The pass pushes the single action `siguiente` derives (stuck wins).
    pasar(&base, inbox, t0 + PLAZO_SECS, &Tecnica, &|_: &str| false).expect("pass");
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 2, "{pm:?}");
    assert!(pm[1].contains("quedó bloqueado"), "{}", pm[1]);
    assert!(
        !pm[1].contains("terminó sin entregar"),
        "one action per push, not one per producer: {}",
        pm[1]
    );
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1,
        "the push opened another commitment"
    );
}

/// A row carrying only what `hechos_de` and `texto` read.
fn fila(de: &str, objeto: Option<&str>) -> relay_log::compromiso::Encargo {
    relay_log::compromiso::Encargo {
        para: "PM-x".to_string(),
        id: "M-9".to_string(),
        de: de.to_string(),
        abierta_ts: CUANDO.to_string(),
        objeto: objeto.map(str::to_string),
        desde: 0,
        head: None,
        progreso_ts: None,
        empujes: 0,
        hechos: None,
        huella: None,
        huella_n: 0,
        huella_ts: None,
        raiz: None,
    }
}

#[test]
fn a_system_reminder_names_the_fact_and_the_blocker_path() {
    // `inbox send --to mergear` is refused, so the reminder must never
    // name it: the obligation closes on the fact, and blockers go to the
    // resolved PO mailbox as `[bloqueo]` citing the id (never a literal
    // `PO.md` nobody reads).
    for de in ["mergear", "lanzador"] {
        let e = fila(de, Some("pr:owner/app#7@abc"));
        let texto = texto(
            &siguiente(e.objeto.as_deref(), &hechos_de(&e)),
            &e,
            "inbox",
            "claude",
        );
        assert!(!texto.contains(&format!("--to {de}")), "{texto}");
        assert!(!texto.contains("[respuesta]"), "{texto}");
        assert!(texto.contains("head nuevo"), "{texto}");
        assert!(texto.contains("merge"), "{texto}");
        assert!(texto.contains("cierre"), "{texto}");
        assert!(texto.contains("[bloqueo]"), "{texto}");
        assert!(texto.contains("--to claude"), "{texto}");
        assert!(!texto.contains("--to PO "), "{texto}");
        assert!(texto.contains("--re M-9"), "{texto}");
    }
}

#[test]
fn a_system_question_names_the_event_never_the_refused_reply() {
    // M-18433: the Stop hook rendered `inbox send --to gate-cola --re
    // M-18433` for a `gate-test:` row, which `inbox send` refuses (system
    // senders never receive). The reminder points at the event that closes
    // it — the green gate run — and at the PO blocker path instead.
    for objeto in [Some("gate-test:demo:m::wobbly"), None] {
        let e = fila("gate-cola", objeto);
        let texto = texto(
            &siguiente(e.objeto.as_deref(), &hechos_de(&e)),
            &e,
            "inbox",
            "claude",
        );
        assert!(!texto.contains("--to gate-cola"), "{texto}");
        assert!(!texto.contains("[respuesta]"), "{texto}");
        assert!(texto.contains("[bloqueo]"), "{texto}");
        assert!(texto.contains("--to claude"), "{texto}");
        assert!(texto.contains("--re M-9"), "{texto}");
    }
    let e = fila("gate-cola", Some("gate-test:demo:m::wobbly"));
    let texto = texto(
        &siguiente(e.objeto.as_deref(), &hechos_de(&e)),
        &e,
        "inbox",
        "claude",
    );
    assert!(texto.contains("gate"), "{texto}");
    assert!(
        texto.contains("--objeto gate-test:demo:m::wobbly"),
        "{texto}"
    );
}

#[test]
fn a_person_reminder_names_the_reply_that_closes_it() {
    // The person branch of `texto` (siguiente.rs): the reply that closes the
    // obligation names the sender, the PO mailbox and the id.
    let e = fila("claude", None);
    let texto = texto(
        &siguiente(e.objeto.as_deref(), &hechos_de(&e)),
        &e,
        "inbox",
        "claude",
    );
    assert!(
        texto.contains("--to claude --from PM-x --re M-9"),
        "{texto}"
    );
}
