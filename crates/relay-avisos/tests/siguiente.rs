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
    huella, siguiente, texto, Accion, DevIdlePush, FinishedDev, Hechos, QuietPr, Stuck,
};
use relay_avisos::terminados::{pasar_terminados, Buzones};
use relay_avisos::trabados::{abrir, de_lanzables, Fila};
use relay_core::epoch_of;
use relay_harness::sesion::Estado;
use relay_notify::mailbox::Mailbox;

const CUANDO: &str = "2026-12-08 15:04 +0000";

fn finished() -> FinishedDev {
    FinishedDev {
        name: "B".to_string(),
        phrase: "terminó sin entregar".to_string(),
        evidence: "sin commits (sesión muerta sin commits observables)".to_string(),
        session: "ses-1".to_string(),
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
                stuck: Some(Stuck::MissingFiles),
                ..Hechos::default()
            }
        ),
        Accion::MissingFiles {
            ticket: "B".to_string()
        }
    );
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
        stuck: Some(Stuck::MissingFiles),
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
        Accion::MissingFiles {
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
                stuck: Some(Stuck::MissingFiles),
                ..Hechos::default()
            },
        ),
        &fila,
        "inbox",
        "claude",
    );
    assert!(
        faltan.starts_with("[encargo] B: no se puede lanzar"),
        "{faltan}"
    );
    assert!(faltan.contains("## Files"), "{faltan}");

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
            &Accion::MissingFiles {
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

/// Criterion 2: the same ticket stuck and with a finished dev produces ONE
/// commitment (held by the PM) whose merged facts drive one `siguiente`
/// action — never two compromiso.
#[test]
fn stuck_and_finished_dev_ensure_one_commitment_with_one_action() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(CUANDO).expect("epoch");

    // Producer 1 (trabados): ticket B has no Files.
    let vigentes = de_lanzables(
        &[Fila {
            ticket: "B".to_string(),
            pm: Some("PM-x".to_string()),
            motivo: Some("sin archivos declarados".to_string()),
        }],
        "claude",
    );
    let lineas = abrir(&base, inbox, &vigentes, "claude", CUANDO).expect("trabados");
    assert_eq!(lineas.len(), 1, "{lineas:?}");
    assert_eq!(textos(inbox, "PM-x").len(), 1, "the stuck notice went out");

    // Producer 2 (terminados): the dev of B ended without delivering.
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
    std::fs::write(
        inbox.join(".lanzar").join("log"),
        "{\"session\":\"ses-1\",\"pm\":\"PM-x\",\"ticket\":\"B\",\"id\":\"B--PM-x--1\"}\n",
    )
    .expect("launch log");
    let mut sesiones = SesionesFalsas::default();
    sesiones.estados.insert("ses-1".to_string(), Estado::Muerta);
    let ahora_ms = t0 * 1000;
    let mut buzones = Buzones {
        base: &base,
        raiz: inbox,
    };
    let avisos = pasar_terminados(inbox, ahora_ms, &sesiones, &mut buzones);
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
    assert!(hechos.contains("MissingFiles"), "{hechos}");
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
    assert!(pm[1].contains("no se puede lanzar"), "{}", pm[1]);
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
