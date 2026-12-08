//! Merge alarms (`alarmas`) over a temporary gestion. Replaces the Python
//! tests of `approvals.alarma_merge_rojo` and `alarma_infra_interrumpida`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_gate::cola::{Entrada, Nuevo};
use relay_gate::cola_io;
use relay_notify::mailbox::Mailbox;
use relay_request::alarmas::{alarma_infra_interrumpida, alarma_merge_rojo, Mundo};
use serde_json::Map;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

struct Env;

impl Entorno for Env {
    fn destinos(&self, clase: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        match clase {
            "autorizacion" => vec!["tecnica".into()],
            "tecnico" => vec!["PM-x".into()],
            _ => vec!["PO".into()],
        }
    }
    fn asistente(&self) -> String {
        "asistente".into()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn ahora(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".into()
    }
    fn despertar(&self, _: &str) {}
}

struct Prueba {
    gestion: PathBuf,
    veredicto: &'static str,
    main_hoy: &'static str,
    despertadas: RefCell<u32>,
}

impl Mundo for Prueba {
    fn entorno(&self) -> &dyn Entorno {
        &Env
    }
    fn gestion(&self, _: &Entrada) -> PathBuf {
        self.gestion.clone()
    }
    fn atribuir(&self, _: &Entrada, _: &[String]) -> (String, String, String) {
        (self.veredicto.into(), "razón".into(), "m1".into())
    }
    fn main_actual(&self, _: &Entrada) -> Option<String> {
        Some(self.main_hoy.into())
    }
    fn linea(&self, p: &Entrada) -> String {
        format!("{} {}", p.id, p.estado)
    }
    fn despertar_cola(&self, _: &Path) {
        *self.despertadas.borrow_mut() += 1;
    }
    fn ahora(&self) -> (f64, String) {
        (2000.0, "t2".into())
    }
}

fn gestion() -> (tempfile::TempDir, PathBuf, Entrada) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("inbox");
    std::fs::create_dir_all(&root).unwrap();
    let n = Nuevo {
        proyecto: "/p/app".into(),
        nombre: "app".into(),
        sha: Some("abc".into()),
        tipo: "merge".into(),
        head: Some("abc".into()),
        pr: Some(7),
        ticket: Some("T-7".into()),
        clase: None,
        quien: Some("PM-x".into()),
        etapa: Some("merge".into()),
        extra: Map::new(),
        ahora_ts: 1.0,
        ahora_iso: "t0".into(),
    };
    let fila = cola_io::enqueue(d.path(), n, "t0").unwrap().fila;
    (d, root, fila)
}

fn sin_leer(root: &Path, buzon: &str) -> Vec<String> {
    Mailbox::new(root, buzon)
        .map(|m| m.messages().unwrap_or_default())
        .unwrap_or_default()
        .into_iter()
        .map(|m| m.text)
        .collect()
}

fn prueba(d: &Path, veredicto: &'static str, main_hoy: &'static str) -> Prueba {
    Prueba {
        gestion: d.to_path_buf(),
        veredicto,
        main_hoy,
        despertadas: RefCell::new(0),
    }
}

const DETALLE: &str = "rojo · tests fallidos: a.B > t1";

#[test]
fn a_red_main_already_has_waits_without_asking_the_pm() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.starts_with("[bloqueo] main rojo: rojo de base"), "{t}");
    assert!(t.contains("la PR espera el arreglo"));
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert_eq!(p.estado, "espera");
    assert_eq!(p.espera_main_sha.as_deref(), Some("m1"));
    assert_eq!(*m.despertadas.borrow(), 1);
    assert!(sin_leer(&root, "PM-x").is_empty());
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
}

#[test]
fn a_red_main_that_moved_requeues_the_pr() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main avanzó y la PR vuelve a la cola"), "{t}");
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert_eq!(p.estado, "encolado");
    assert_eq!(p.resto["reencolado_main_sha"], "m2");
}

#[test]
fn a_pr_red_reaches_the_pm_and_the_po_once() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("· falla solo con tu PR"), "{t}");
    assert!(t.contains(&format!("· {} rojo", fila.id)), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    let constancia = d.path().join(".sesiones/estado-avisos.jsonl");
    assert_eq!(
        std::fs::read_to_string(&constancia)
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
}

#[test]
fn a_lock_refusal_asks_the_authorization_holder() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rechazado", "Candados: 2 assert borrados", &m)
        .unwrap()
        .unwrap();
    assert!(
        t.contains("Pide autorización con `mergear --pr 7 --candados-ok"),
        "{t}"
    );
    assert_eq!(sin_leer(&root, "tecnica").len(), 1);
    assert!(!d.path().join(".sesiones/estado-avisos.jsonl").exists());
}

#[test]
fn an_infra_interruption_notices_once() {
    let (_d, root, fila) = gestion();
    let t = alarma_infra_interrumpida(&root, &fila, "sin-resultados: junit vacío\nmás", &Env)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        "[aviso] interrumpido por infraestructura, reintentado: sin-resultados: junit vacío; sin firma ni devolución al PM"
    );
    assert!(alarma_infra_interrumpida(&root, &fila, "otra", &Env)
        .unwrap()
        .is_none());
}

#[test]
fn an_inconclusive_attribution_reaches_the_pm_with_its_reason() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "no-concluyente", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("· atribución: no concluyente (razón)"), "{t}");
    assert!(!t.contains("falla solo con tu PR"), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    assert_eq!(cola_io::leer(d.path()).unwrap()[0].estado, "encolado");
}
