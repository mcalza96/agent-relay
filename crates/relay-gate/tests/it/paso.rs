//! One gate queue step (GATE-PASO): claims what the slots allow, launches
//! each child through the caller's launcher, writes its pid and returns.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

use relay_gate::cola::{Entrada, Nuevo};
use relay_gate::cola_io;
use relay_gate::paso::{self, Cupo, Lanzador};
use serde_json::{Map, Value};

fn nuevo(sha: &str, tipo: &str, ticket: &str) -> Nuevo {
    Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some(sha.to_string()),
        tipo: tipo.to_string(),
        head: None,
        pr: None,
        ticket: Some(ticket.to_string()),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some(tipo.to_string()),
        extra: Map::new(),
        ahora_ts: 1_700_000_000.0,
        ahora_iso: "2024-01-01T00:00:00+00:00".to_string(),
    }
}

/// Hands out pids from 9000 and records what it launched; fails from `falla_en`.
struct Falso {
    lanzados: Vec<String>,
    falla_en: Option<usize>,
}

impl Lanzador for Falso {
    fn lanzar(&mut self, _gestion: &Path, fila: &Entrada) -> Result<u32, String> {
        if self.falla_en == Some(self.lanzados.len()) {
            return Err("sin python".to_string());
        }
        self.lanzados.push(fila.id.clone());
        Ok(9000 + u32::try_from(self.lanzados.len()).unwrap())
    }
}

fn cupo(concurrencia: usize, carril: usize) -> Cupo {
    Cupo {
        concurrencia,
        carril,
        entregas_primero: false,
    }
}

#[test]
fn a_step_launches_as_many_children_as_the_slots_allow_and_writes_each_owner() {
    let dir = tempfile::tempdir().unwrap();
    for (sha, t) in [("aaa", "T-1"), ("bbb", "T-2"), ("ccc", "T-3")] {
        cola_io::enqueue(dir.path(), nuevo(sha, "entrega", t), "t").unwrap();
    }
    let mut falso = Falso {
        lanzados: Vec::new(),
        falla_en: None,
    };
    let hecho = paso::paso(dir.path(), cupo(2, 0), &mut falso, 1).unwrap();
    assert_eq!(hecho.lanzados.len(), 2);
    assert!(hecho.fallidos.is_empty());
    let filas = cola_io::leer(dir.path()).unwrap();
    let corriendo: Vec<_> = filas.iter().filter(|p| p.estado == "corriendo").collect();
    assert_eq!(corriendo.len(), 2);
    for (id, pid) in &hecho.lanzados {
        let fila = filas.iter().find(|p| &p.id == id).unwrap();
        assert_eq!(fila.resto.get("dueno"), Some(&Value::from(*pid)));
    }
    assert_eq!(filas.iter().filter(|p| p.estado == "encolado").count(), 1);
}

/// Stands for a child faster than its parent: at launch it reads whether
/// the queue lock is already free, which is when it would claim its row.
struct HijoRapido {
    bloqueo_libre: bool,
}

impl Lanzador for HijoRapido {
    fn lanzar(&mut self, gestion: &Path, _fila: &Entrada) -> Result<u32, String> {
        let ruta = gestion.join(".sesiones").join(cola_io::BLOQUEO);
        self.bloqueo_libre = relay_core::fs::try_lock_path(&ruta).is_ok();
        Ok(9001)
    }
}

/// A child that claimed its row before the owner was written refused it and
/// left the row `corriendo` with a dead owner (mcview G-428, 20 minutes).
#[test]
fn a_child_cannot_claim_its_row_before_its_pid_is_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    let mut hijo = HijoRapido {
        bloqueo_libre: true,
    };
    paso::paso(dir.path(), cupo(1, 0), &mut hijo, 1).unwrap();
    assert!(!hijo.bloqueo_libre, "the child starts under the queue lock");
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas[0].resto.get("dueno"), Some(&Value::from(9001)));
}

#[test]
fn a_full_queue_step_launches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    let mut falso = Falso {
        lanzados: Vec::new(),
        falla_en: None,
    };
    paso::paso(dir.path(), cupo(1, 0), &mut falso, 1).unwrap();
    cola_io::enqueue(dir.path(), nuevo("bbb", "entrega", "T-2"), "t").unwrap();
    let segundo = paso::paso(dir.path(), cupo(1, 0), &mut falso, 1).unwrap();
    assert!(segundo.lanzados.is_empty());
    assert_eq!(falso.lanzados.len(), 1);
}

#[test]
fn a_child_that_cannot_start_stops_the_step_and_keeps_the_row_for_the_harvest() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    cola_io::enqueue(dir.path(), nuevo("bbb", "entrega", "T-2"), "t").unwrap();
    let mut falso = Falso {
        lanzados: Vec::new(),
        falla_en: Some(0),
    };
    let hecho = paso::paso(dir.path(), cupo(2, 0), &mut falso, 7).unwrap();
    assert!(hecho.lanzados.is_empty());
    assert_eq!(hecho.fallidos.len(), 1);
    let filas = cola_io::leer(dir.path()).unwrap();
    let tomada = filas.iter().find(|p| p.id == hecho.fallidos[0].0).unwrap();
    assert_eq!(tomada.estado, "corriendo");
    assert_eq!(tomada.resto.get("dueno"), None);
    assert_eq!(tomada.resto.get("drenador"), Some(&Value::from(7)));
    assert_eq!(filas.iter().filter(|p| p.estado == "encolado").count(), 1);
}

#[test]
fn high_load_runs_one_suite_with_deliveries_first_and_keeps_the_lane() {
    // CARRIL-CON-CARGA: high load narrows the suites to one and puts
    // deliveries first, but the delivery lane stays as configured.
    let c = Cupo::con_carga(3, 1, Some(20.0), 10);
    assert_eq!((c.concurrencia, c.carril, c.entregas_primero), (1, 1, true));
    let c = Cupo::con_carga(3, 0, Some(20.0), 10);
    assert_eq!((c.concurrencia, c.carril, c.entregas_primero), (1, 0, true));
    let c = Cupo::con_carga(3, 1, Some(2.0), 10);
    assert_eq!(
        (c.concurrencia, c.carril, c.entregas_primero),
        (3, 1, false)
    );
    let c = Cupo::con_carga(3, 1, None, 10);
    assert_eq!(
        (c.concurrencia, c.carril, c.entregas_primero),
        (3, 1, false)
    );
}

#[test]
fn slots_come_from_the_machine_config_with_defaults() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(paso::topes(dir.path()), (2, 1));
    std::fs::write(
        dir.path().join("config.toml"),
        "[topes]\ngate_concurrencia = 3\ngate_carril_entrega = 0\n",
    )
    .unwrap();
    assert_eq!(paso::topes(dir.path()), (3, 0));
    std::fs::write(
        dir.path().join("config.toml"),
        "[topes]\ngate_concurrencia = 0\n",
    )
    .unwrap();
    assert_eq!(paso::topes(dir.path()).0, 2);
}

#[test]
fn the_log_is_named_by_the_root_of_the_retry_chain() {
    let mut fila: Entrada = serde_json::from_value(serde_json::json!({
        "id": "G-2", "seq": 2, "tipo": "merge", "estado": "corriendo",
        "sha": "0123456789abcdef", "reencolado_de": "G-1"}))
    .unwrap();
    assert_eq!(paso::nombre_log(&fila), "0123456789ab-G-1.log");
    fila.resto.remove("reencolado_de");
    fila.sha = None;
    assert_eq!(paso::nombre_log(&fila), "sin-sha-G-2.log");
}

/// No such pid on any machine: `kill` fails, so the owner counts as dead.
const MUERTO: i64 = 2_000_000_000;

#[test]
fn rescue_marks_a_row_with_no_live_owner_interrupted_and_requeues_it_once() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    let hechos = paso::rescatar(dir.path(), 2.0, "2030-01-01T00:00:00+00:00").unwrap();
    let filas = cola_io::leer(dir.path()).unwrap();
    let vieja = filas.iter().find(|p| p.id == tomada.id).unwrap();
    assert_eq!(vieja.estado, "interrumpido");
    assert_eq!(
        vieja.resto.get("motivo"),
        Some(&Value::from("worker muerto a mitad de corrida"))
    );
    let nueva = filas.iter().find(|p| p.estado == "encolado").unwrap();
    assert_eq!(
        nueva.resto.get("reencolado_de"),
        Some(&Value::from(tomada.id.clone()))
    );
    assert!(hechos
        .iter()
        .any(|(id, e)| id == &nueva.id && e == "encolado"));
}

#[test]
fn rescue_closes_a_row_carrying_its_run_verdict() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    cola_io::record_verdict(dir.path(), &tomada.id, "ok", "d", 5.0).unwrap();
    let hechos = paso::rescatar(dir.path(), 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    let filas = cola_io::leer(dir.path()).unwrap();
    let fila = filas.iter().find(|p| p.id == tomada.id).unwrap();
    assert_eq!(fila.estado, "ok");
    assert!(filas.iter().all(|p| p.estado != "encolado"));
    assert_eq!(hechos, vec![(tomada.id.clone(), "ok".to_string())]);
}

#[test]
fn rescue_leaves_a_row_with_a_live_owner_alone() {
    let dir = tempfile::tempdir().unwrap();
    cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", "T-1"), "t").unwrap();
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    let yo = std::process::id();
    cola_io::lanzar_con_dueno(dir.path(), &tomada.id, || Ok(yo))
        .unwrap()
        .unwrap();
    let hechos = paso::rescatar(dir.path(), 2.0, "2030-01-01T00:00:00+00:00").unwrap();
    assert!(hechos.is_empty());
    let filas = cola_io::leer(dir.path()).unwrap();
    let fila = filas.iter().find(|p| p.id == tomada.id).unwrap();
    assert_eq!(fila.estado, "corriendo");
}

// ---------------------------------------------------------------------------
// M-93380: the signature lands mid-run, after `aprobar` saw the row alive.
// The orphaned run fails for the signature: the rescue requeues at once
// instead of waiting for a wake-up that never comes.
// ---------------------------------------------------------------------------

fn nuevo_merge(head: &str, pr: u64, ticket: &str) -> Nuevo {
    let mut n = nuevo(head, "merge", ticket);
    n.sha = Some(head.to_string());
    n.head = Some(head.to_string());
    n.pr = Some(pr);
    n
}

fn firma_registrada(gestion: &Path, pr: u64, head: &str) {
    let ses = cola_io::sesiones(gestion).unwrap();
    std::fs::write(
        ses.join("aprobaciones.jsonl"),
        format!("{{\"pr\":{pr},\"sha\":\"{head}\",\"por\":\"tecnica\"}}\n"),
    )
    .unwrap();
}

fn falta_firma(pr: u64, head: &str) -> String {
    format!("faltan aprobaciones tecnica para PR #{pr} sobre HEAD {head}; registra con: aprobar")
}

#[test]
fn rescue_requeues_a_signature_red_when_the_signature_landed_mid_run() {
    let dir = tempfile::tempdir().unwrap();
    let head = "h".repeat(40);
    cola_io::enqueue(dir.path(), nuevo_merge(&head, 7, "T-7"), "t").unwrap();
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    cola_io::record_verdict(dir.path(), &tomada.id, "rojo", &falta_firma(7, &head), 5.0).unwrap();
    firma_registrada(dir.path(), 7, &head);
    let hechos = paso::rescatar(dir.path(), 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas.len(), 2);
    let vieja = filas.iter().find(|p| p.id == tomada.id).unwrap();
    assert_eq!(vieja.estado, "rojo");
    assert_eq!(
        vieja.resto.get("detalle").and_then(Value::as_str),
        Some(falta_firma(7, &head).as_str())
    );
    let nueva = filas.iter().find(|p| p.estado == "encolado").unwrap();
    assert_eq!(nueva.pr, Some(7));
    assert_eq!(nueva.head.as_deref(), Some(head.as_str()));
    assert_eq!(
        nueva.resto.get("reencolado_de"),
        Some(&Value::from(tomada.id.clone()))
    );
    assert!(filas.iter().all(|p| p.estado != "espera"));
    assert!(hechos.contains(&(tomada.id.clone(), "rojo".to_string())));
    assert!(hechos.contains(&(nueva.id.clone(), "encolado".to_string())));
}

#[test]
fn rescue_leaves_the_row_red_for_the_signature_when_none_landed_mid_run() {
    let dir = tempfile::tempdir().unwrap();
    let head = "h".repeat(40);
    cola_io::enqueue(dir.path(), nuevo_merge(&head, 7, "T-7"), "t").unwrap();
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    cola_io::record_verdict(dir.path(), &tomada.id, "rojo", &falta_firma(7, &head), 5.0).unwrap();
    let hechos = paso::rescatar(dir.path(), 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].estado, "rojo");
    assert_eq!(
        filas[0].resto.get("detalle").and_then(Value::as_str),
        Some(falta_firma(7, &head).as_str())
    );
    assert!(filas[0].resto.get("espera").is_none());
    assert_eq!(hechos, vec![(tomada.id.clone(), "rojo".to_string())]);
}

#[test]
fn rescue_does_not_requeue_a_signature_retry_failing_again() {
    // M-93416: the retry queued by the rescue above runs and fails again
    // for the signature with the same recorded rows (`hay_firma` true but
    // the approval decision still red): it stays red, no new row. Only a
    // new signature wakes the sweep.
    let dir = tempfile::tempdir().unwrap();
    let head = "h".repeat(40);
    cola_io::enqueue(dir.path(), nuevo_merge(&head, 7, "T-7"), "t").unwrap();
    let primera = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    cola_io::record_verdict(dir.path(), &primera.id, "rojo", &falta_firma(7, &head), 5.0).unwrap();
    firma_registrada(dir.path(), 7, &head);
    let _ = paso::rescatar(dir.path(), 6.0, "2030-01-01T00:00:00+00:00").unwrap();
    let reintento = cola_io::leer(dir.path())
        .unwrap()
        .into_iter()
        .find(|p| p.estado == "encolado")
        .expect("rescue requeued the first red");
    let tomada = cola_io::claim(dir.path(), 1, 0, false, MUERTO)
        .unwrap()
        .unwrap();
    assert_eq!(tomada.id, reintento.id);
    cola_io::record_verdict(dir.path(), &tomada.id, "rojo", &falta_firma(7, &head), 7.0).unwrap();
    let hechos = paso::rescatar(dir.path(), 8.0, "2030-01-01T00:01:00+00:00").unwrap();
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas.len(), 2);
    assert!(filas.iter().all(|p| p.estado != "encolado"));
    let fila = filas.iter().find(|p| p.id == tomada.id).unwrap();
    assert_eq!(fila.estado, "rojo");
    assert!(fila.resto.get("espera").is_none());
    assert!(fila.resto.get("motivo").is_none());
    assert_eq!(hechos, vec![(tomada.id.clone(), "rojo".to_string())]);
}

// ---------------------------------------------------------------------------
// VIGIA-SIN-FALSO-CAIDO: a queued delivery whose receipt is already final
// leaves before taking a slot — no child, no phases, no log — with the
// reason on the row. A second row behind it still runs.
#[test]
fn a_row_with_a_final_receipt_leaves_before_the_slot_with_no_phases() {
    let dir = tempfile::tempdir().unwrap();
    let gestion = dir.path();
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    // `receipt_at` reads the live file when no event base exists yet.
    std::fs::write(
        inbox.join(".lanzar").join("P-9.delivery"),
        r#"{"id":"P-9","status":"closed"}"#,
    )
    .unwrap();
    let mut cerrado = nuevo("aaa", "entrega", "T-9");
    cerrado.extra.insert(
        "root".into(),
        Value::from(inbox.to_string_lossy().into_owned()),
    );
    cerrado
        .extra
        .insert("request_id".into(), Value::from("P-9"));
    cola_io::enqueue(gestion, cerrado, "t").unwrap();
    cola_io::enqueue(gestion, nuevo("bbb", "entrega", "T-1"), "t").unwrap();
    let mut falso = Falso {
        lanzados: Vec::new(),
        falla_en: None,
    };
    let hecho = paso::paso(gestion, cupo(2, 0), &mut falso, 1).unwrap();
    // The second row still ran; the closed one never started a child.
    assert_eq!(falso.lanzados.len(), 1);
    assert_eq!(hecho.lanzados.len(), 1);
    assert_eq!(hecho.fallidos.len(), 1);
    let (id, motivo) = &hecho.fallidos[0];
    assert!(motivo.contains("closed"), "{motivo}");
    assert!(motivo.contains("sin correr fases"), "{motivo}");
    let filas = cola_io::leer(gestion).unwrap();
    let fila = filas.iter().find(|p| &p.id == id).unwrap();
    assert_eq!(fila.estado, "error");
    assert_eq!(
        fila.resto.get("detalle").and_then(Value::as_str),
        Some(motivo.as_str())
    );
    // No child ever started for the refused row: its log stays empty.
    assert!(!gestion.join(".sesiones").join("gate-logs").exists());
    // And the refusal is terminal: the row never goes back to the queue.
    assert!(filas.iter().all(|p| p.estado != "encolado" || p.id != *id));
}
