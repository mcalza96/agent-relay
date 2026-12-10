//! Merge alarms (`alarmas`) over a temporary gestion. Replaces the Python
//! tests of `approvals.alarma_merge_rojo` and `alarma_infra_interrumpida`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_avisos::envio::{self, Envio};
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

/// Unread rows starting with `[bloqueo]`, in any of the test mailboxes.
fn rojos(root: &Path) -> Vec<String> {
    ["PM-x", "tecnica", "PO", "asistente"]
        .iter()
        .flat_map(|b| {
            Mailbox::new(root, b)
                .and_then(|m| m.messages())
                .unwrap_or_default()
        })
        .filter(|m| m.unread())
        .map(|m| m.text)
        .filter(|t| t.starts_with("[bloqueo]"))
        .collect()
}

/// A second gate row for the same PR and head (another attempt, another id).
/// Cloned, not enqueued: the queue dedups the same live request.
fn otra_fila(fila: &Entrada) -> Entrada {
    let mut f = fila.clone();
    f.id = format!("{}-reintento", fila.id);
    f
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
const INFRA: &str = "sin-resultados: junit vacío";

#[test]
fn a_red_main_already_has_waits_without_asking_the_pm() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.starts_with("[bloqueo] #7 main rojo, en espera"), "{t}");
    assert!(
        t.contains(&format!("relay gate_cola estado {}", fila.id)),
        "{t}"
    );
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
fn an_infra_red_main_that_moved_requeues_the_pr() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", INFRA, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main rojo, reencolado"), "{t}");
    assert!(
        t.contains(&format!("relay gate_cola estado {}", fila.id)),
        "{t}"
    );
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert_eq!(p.estado, "encolado");
    assert_eq!(p.resto["reencolado_main_sha"], "m2");
}

#[test]
fn a_test_red_main_does_not_requeue_on_main_move() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "main-rojo", "m2");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("main rojo, sin reencola"), "{t}");
    assert!(
        t.contains(&format!("relay gate_cola estado {}", fila.id)),
        "{t}"
    );
    let p = cola_io::leer(d.path()).unwrap().remove(0);
    assert!(p.resto.get("reencolado_main_sha").is_none());
    assert_eq!(*m.despertadas.borrow(), 0);
    assert!(alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .is_none());
}

#[test]
fn a_pr_red_reaches_only_the_pm_once() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        format!(
            "[bloqueo] #7 merge rojo · 1 tests · relay gate_cola estado {}",
            fila.id
        )
    );
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    // AVISO-MERGE-CORTO: one send per fact, no `estado` duplicate.
    assert!(!d.path().join(".sesiones/estado-avisos.jsonl").exists());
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

/// MERGE-MOTIVO-PERDIDO: a precheck refusal names the rejecting rule
/// verbatim instead of `merge rojo · 0 tests`.
#[test]
fn a_precheck_refusal_names_the_rejecting_rule_verbatim() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let motivo = "test-types rule 2 (D-334): name with incident id (m1447) at tests/test_m1447.py:2. Rename without the id.";
    let t = alarma_merge_rojo(&root, &fila, "rechazado", motivo, &m)
        .unwrap()
        .unwrap();
    assert!(t.contains("test-types rule 2 (D-334)"), "{t}");
    assert!(!t.contains("0 tests"), "{t}");
    assert!(!t.contains("merge rojo"), "{t}");
    assert!(!t.contains('\n'), "{t}");
    assert!(t.len() <= 160, "{t}");
    assert!(
        t.contains(&format!("relay gate_cola estado {}", fila.id)),
        "{t}"
    );
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    // Idempotent: the same refusal notices once.
    assert!(alarma_merge_rojo(&root, &fila, "rechazado", motivo, &m)
        .unwrap()
        .is_none());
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
fn an_inconclusive_attribution_reaches_the_pm_short() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "no-concluyente", "m1");
    let t = alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
        .unwrap()
        .unwrap();
    assert_eq!(
        t,
        format!(
            "[bloqueo] #7 merge rojo · 1 tests · relay gate_cola estado {}",
            fila.id
        )
    );
    assert!(!t.contains("falla solo con tu PR"), "{t}");
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    assert_eq!(cola_io::leer(d.path()).unwrap()[0].estado, "encolado");
}

/// AVISO-MERGE-CORTO Done 1: two reds of the same PR leave one unread row
/// (the second); after the merge its unread reds are gone.
#[test]
fn two_reds_of_one_pr_leave_the_second_and_merge_retires_them() {
    let (d, root, fila1) = gestion();
    let fila2 = otra_fila(&fila1);
    assert_ne!(fila1.id, fila2.id);
    let m = prueba(d.path(), "pr-rojo", "m1");
    // `frontera` only in a failing test's name: tecnico, never autorizacion.
    let t1 = alarma_merge_rojo(
        &root,
        &fila1,
        "rojo",
        "rojo · tests fallidos: a.B > test_frontera_borde",
        &m,
    )
    .unwrap()
    .unwrap();
    assert!(!t1.contains("test_frontera"), "{t1}");
    assert!(sin_leer(&root, "tecnica").is_empty(), "{t1}");
    assert_eq!(rojos(&root).len(), 1);
    let t2 = alarma_merge_rojo(
        &root,
        &fila2,
        "rojo",
        "rojo · tests fallidos: a.B > test_otro",
        &m,
    )
    .unwrap()
    .unwrap();
    assert_ne!(t1, t2);
    let pm = sin_leer(&root, "PM-x");
    assert_eq!(pm.len(), 2);
    assert_eq!(pm[1], format!("{t2} {{clase:tecnico}}"));
    assert!(pm[0].contains("reemplazado por"), "{}", pm[0]);
    assert_eq!(rojos(&root).len(), 1);
    // The merge (the same keyed send `cerrar_tras_merge` does) retires the red.
    let (hecho, objeto, head) = relay_avisos::envio::hecho_merge(7, "abc", "ok");
    envio::enviar(
        &root,
        &Envio {
            clase: "resultado",
            remitente: "mergear",
            texto: "[encargo] T-7 integrado",
            ticket: Some("T-7"),
            pr: Some(7),
            pm: Some("PM-x"),
            hecho: Some(&hecho),
            objeto: Some(&objeto),
            head: Some(&head),
        },
        &Env,
    )
    .unwrap();
    assert!(rojos(&root).is_empty());
}

/// AVISO-MERGE-CORTO Done 2: the authorization class comes from the gate's
/// rejection reason (before `tests fallidos:`), never from test names.
#[test]
fn frontera_only_in_a_test_name_is_not_authorization() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    alarma_merge_rojo(
        &root,
        &fila,
        "rojo",
        "gate rechazado (1); tests fallidos: x.Y > test_frontera_z",
        &m,
    )
    .unwrap()
    .unwrap();
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
    assert!(sin_leer(&root, "tecnica").is_empty());
}

/// …while a frontera/candados rule in the reason asks the holder.
#[test]
fn frontera_in_the_reason_asks_the_authorization_holder() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    alarma_merge_rojo(&root, &fila, "rechazado", "frontera: el PR toca base", &m)
        .unwrap()
        .unwrap();
    assert_eq!(sin_leer(&root, "tecnica").len(), 1);
    assert_eq!(sin_leer(&root, "PM-x").len(), 1);
}

/// AVISO-MERGE-CORTO Done 3: every red notice is one line ≤ 160 chars
/// naming its gate row.
#[test]
fn every_red_notice_is_one_short_line_naming_its_gate_row() {
    let (d, root, fila) = gestion();
    let m = prueba(d.path(), "pr-rojo", "m1");
    let mut pares = vec![(
        fila.id.clone(),
        alarma_merge_rojo(&root, &fila, "rojo", DETALLE, &m)
            .unwrap()
            .unwrap(),
    )];
    let (e, root2, fila2) = gestion();
    let m2 = prueba(e.path(), "pr-rojo", "m1");
    pares.push((
        fila2.id.clone(),
        alarma_merge_rojo(
            &root2,
            &fila2,
            "rechazado",
            "Candados: 2 assert borrados",
            &m2,
        )
        .unwrap()
        .unwrap(),
    ));
    let (f, root3, fila3) = gestion();
    let m3 = prueba(f.path(), "main-rojo", "m1");
    pares.push((
        fila3.id.clone(),
        alarma_merge_rojo(&root3, &fila3, "rojo", DETALLE, &m3)
            .unwrap()
            .unwrap(),
    ));
    let (g, root4, fila4) = gestion();
    let m4 = prueba(g.path(), "main-rojo", "m2");
    pares.push((
        fila4.id.clone(),
        alarma_merge_rojo(&root4, &fila4, "rojo", DETALLE, &m4)
            .unwrap()
            .unwrap(),
    ));
    assert_eq!(pares.len(), 4);
    for (id, t) in &pares {
        assert!(t.starts_with("[bloqueo]"), "{t}");
        assert!(!t.contains('\n'), "{t}");
        assert!(t.len() <= 160, "{t}");
        assert!(t.contains(&format!("relay gate_cola estado {id}")), "{t}");
    }
}
