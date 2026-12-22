//! AVISOS-MOTOR-HECHO: one notice per fact, not per (ticket, mailbox).
//!
//! The motor step used to key every notice with the step event: the first
//! notice of a ticket to a mailbox consumed the idempotence key and every
//! later one was dropped as `duplicated`. Two notices with DIFFERENT facts
//! must both arrive; the SAME fact repeated stays deduplicated.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_motor::daemon::{tick, Avisar, Tick};
use relay_engine_motor::reconciliar::{Paso, SalidaPaso};
use relay_notify::mailbox::{Mailbox, SendRequest};
use std::path::{Path, PathBuf};

const PM: &str = "PM-x";
const TICKET: &str = "T--PM-x--1";

/// Motor step returning a fixed output once.
struct PasoFijo {
    salida: SalidaPaso,
}

impl Paso for PasoFijo {
    fn evento(&self) -> &'static str {
        "motor-avanzar"
    }

    fn pasar(&mut self, _inbox: &Path, _repo: &str, _ahora: f64, _cuando: &str) -> SalidaPaso {
        std::mem::take(&mut self.salida)
    }
}

/// Alarm sink that sends through the real mailbox, like `relay motor`.
struct Buzon;

impl Avisar for Buzon {
    fn avisar(
        &mut self,
        raiz_inbox: &Path,
        po: &str,
        ticket: &str,
        evento: Option<&str>,
        texto: &str,
        cuando: &str,
    ) {
        Mailbox::new(raiz_inbox, po)
            .and_then(|b| {
                b.send(&SendRequest {
                    sender: "motor",
                    text: texto,
                    when: cuando,
                    ticket,
                    event: evento,
                })
            })
            .expect("notice sent");
    }
}

/// One registered project on disk: `(dir, casa, mailbox root)`.
fn casa() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let casa = dir.path().join("casa");
    let repo = dir.path().join("repo");
    let gestion = dir.path().join("gestion");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            repo.display(),
            gestion.display()
        ),
    )
    .unwrap();
    (dir, casa, gestion.join("inbox"))
}

/// Runs one tick whose motor step emits `salida`.
fn correr(casa: &Path, salida: SalidaPaso) {
    let mut paso = PasoFijo { salida };
    let mut avisos = Buzon;
    let fuente: Vec<(f64, f64)> = Vec::new();
    tick(Tick {
        casa,
        ahora: 1_000.0,
        scheduled_wait_s: 60.0,
        sin_latido_min: relay_engine_motor::daemon::SIN_LATIDO_MIN,
        drenar: false,
        fuente: &fuente,
        avisos: &mut avisos,
        relay_procesos: 0,
        relay_umbral: relay_engine_motor::daemon::RELAY_PROCESOS_ALARMA,
        sleep_hold: None,
        legacy: None,
        reconciliar: None,
        motor: Some(&mut paso),
        tmp_roots: &[],
    });
}

fn aviso(hecho: &str, texto: &str) -> (String, String, Option<String>, String) {
    (
        PM.to_string(),
        TICKET.to_string(),
        Some(hecho.to_string()),
        texto.to_string(),
    )
}

fn textos(inbox: &Path) -> Vec<String> {
    Mailbox::new(inbox, PM)
        .unwrap()
        .messages()
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect()
}

#[test]
fn two_facts_for_one_ticket_and_mailbox_both_arrive() {
    let (_dir, casa, inbox) = casa();
    correr(
        &casa,
        SalidaPaso {
            avisos: vec![
                aviso("resume:sin-causa", "[encargo] pedido detenido sin commit"),
                aviso("motor:registrar", "[encargo] no pudo aplicar registrar"),
            ],
            ..SalidaPaso::default()
        },
    );
    let textos = textos(&inbox);
    assert_eq!(textos.len(), 2, "both facts arrive: {textos:?}");
    assert!(
        textos.iter().any(|t| t.contains("pedido detenido")),
        "{textos:?}"
    );
    assert!(
        textos
            .iter()
            .any(|t| t.contains("no pudo aplicar registrar")),
        "{textos:?}"
    );
}

#[test]
fn the_same_fact_twice_stays_deduplicated() {
    let (_dir, casa, inbox) = casa();
    correr(
        &casa,
        SalidaPaso {
            avisos: vec![
                aviso(
                    "motor:registrar",
                    "[encargo] no pudo aplicar registrar: rojo",
                ),
                aviso(
                    "motor:registrar",
                    "[encargo] no pudo aplicar registrar: rojo (reescrito)",
                ),
            ],
            ..SalidaPaso::default()
        },
    );
    let textos = textos(&inbox);
    assert_eq!(textos.len(), 1, "one fact, one notice: {textos:?}");
}
