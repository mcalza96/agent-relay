//! OBLIGATIONS-ONE-STORE: which messages open an obligation, the object a dev
//! implies, a dev's `[bloqueo]` closing by event, and the technical role's
//! own obligation escalating to the owner.
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::{abre, objeto_implicito, PLAZO_SECS};
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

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

fn textos(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

/// Roles the fixture declares: only these mailboxes are managed.
fn cfg() -> relay_config::ProyectoConfig {
    let mut cfg = relay_config::ProyectoConfig::vacia();
    for (rol, buzon) in [("pm-x", "PM-x"), ("pm-y", "PM-y")] {
        cfg.roles.insert(
            rol.to_string(),
            relay_config::roles::RolEntrada {
                buzon: Some(buzon.to_string()),
                ..Default::default()
            },
        );
    }
    cfg
}

#[test]
fn every_request_for_action_opens_one_and_nothing_else_does() {
    let cfg = cfg();
    assert!(abre("[bloqueo] x", "dev-T", "PM-x", false, &cfg));
    assert!(abre("[bloqueo] x", "PM-x", "claude", false, &cfg));
    assert!(abre("[bloqueo] x", "claude", "PM-x", false, &cfg));
    assert!(abre("[decisión] ¿A o B?", "PM-x", "claude", false, &cfg));
    assert!(abre("[decision] A o B", "PM-x", "claude", false, &cfg));
    // A directive from the PO, a PM to another PM, a system sender, oneself.
    assert!(!abre("[decisión] hazlo", "claude", "PM-x", false, &cfg));
    assert!(!abre("[decisión] x", "PM-x", "PM-y", false, &cfg));
    // The PM's question to the PO opens; the PO's directive to a PM does not.
    assert!(abre("[decisión] ¿A o B?", "PM-x", "PO", false, &cfg));
    assert!(!abre("[decisión] hazlo", "PO", "PM-x", false, &cfg));
    assert!(!abre("[bloqueo] x", "motor", "claude", false, &cfg));
    assert!(!abre("[bloqueo] x", "claude", "claude", false, &cfg));
    assert!(!abre("[respuesta] x", "PM-x", "claude", false, &cfg));
}

#[test]
fn a_dev_implies_its_ticket_without_the_round() {
    for (de, objeto) in [
        ("dev-RESOURCES-CACHE", Some("ticket:RESOURCES-CACHE")),
        ("dev-RUST-92-DIST", Some("ticket:RUST-92-DIST")),
        (
            "dev-FLUJO-BLOQUEO-SOLO-PM-R3",
            Some("ticket:FLUJO-BLOQUEO-SOLO-PM"),
        ),
        ("dev-T-REX", Some("ticket:T-REX")),
        (
            "dev-PM-MECHANICAL-BY-CODE--PM-calidad--20261208214036-69690",
            Some("ticket:PM-MECHANICAL-BY-CODE"),
        ),
        ("PM-x", None),
        ("claude", None),
        ("dev-", None),
        ("dev-a b", None),
    ] {
        assert_eq!(objeto_implicito(de).as_deref(), objeto, "{de}");
    }
}

/// Walk `pedido` through `pasos` receipt statuses through the live path
/// (typed events only): the launch and the delivery the dev's ticket
/// commitment moves on.
fn caminar(inbox: &std::path::Path, pedido: &str, pasos: &[&str], n0: u32) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str| {
        serde_json::json!({
            "ticket": "T", "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses-1",
            "status": status, "commit": BASE, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    for (k, status) in pasos.iter().enumerate() {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &cuerpo(status),
            "2026-12-12T00:00:00Z",
            "test",
            &format!("d-{}", n0 + k as u32),
        )
        .expect("receipt write");
    }
}

#[test]
fn a_dev_bloqueo_closes_when_its_ticket_is_delivered() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    caminar(inbox, "T--PM-x--1", &["pending", "lanzado"], 0);
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "dev-T",
        ABIERTA,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + PLAZO_SECS, &Tecnica, &|_: &str| false).expect("pass");
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );
    caminar(inbox, "T--PM-x--1", &["en_gate"], 2);

    let reporte = pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &Tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .is_empty());
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated a bloqueo whose ticket moved"
    );
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l == "compromiso M-7 de PM-x: ticket T delivered (T--PM-x--1)"),
        "{:?}",
        reporte.lineas
    );
}

#[test]
fn the_technical_role_own_obligation_escalates_to_the_owner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "claude",
        "M-7",
        "PM-x",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &Tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &Tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    let propios = textos(inbox, "claude");
    let dueno: Vec<_> = propios
        .iter()
        .filter(|t| t.starts_with("[al-dueño] obligación vencida: claude no respondió M-7"))
        .collect();
    assert_eq!(dueno.len(), 1, "{propios:?}");
    assert!(
        !propios.iter().any(|t| t.starts_with("[bloqueo]")),
        "escalated to itself: {propios:?}"
    );
}
