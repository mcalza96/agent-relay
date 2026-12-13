//! DETENER-SESION-SERVICIO: stopping a service dev stops its whole session
//! tree through the receipt's session, even with no `opencode run` process.
//!
//! The fixture is a throwaway opencode store: a dev with a child and a
//! grandchild (`parent_id` chain, all busy) plus an unrelated busy session.
//! `detener_arbol` drives an injected interrupt (the service double), so no
//! process table is involved at all.

use relay_harness::sesion::{arbol_sesiones, detener_arbol, hijas, Opencode};
use rusqlite::Connection;
use std::cell::RefCell;
use std::collections::HashSet;

fn store() -> (tempfile::TempDir, Opencode) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
          directory text, time_archived integer, time_busy integer, time_idle integer);",
    )
    .unwrap();
    for (id, parent, busy, idle) in [
        ("ses-dev", None, 30, 20),
        ("ses-hija", Some("ses-dev"), 30, 20),
        ("ses-nieta", Some("ses-hija"), 30, 20),
        ("ses-otra", None, 30, 20),
    ] {
        db.execute(
            "insert into session_v2 (id, parent_id, time_busy, time_idle) values (?1, ?2, ?3, ?4)",
            rusqlite::params![id, parent, busy, idle],
        )
        .unwrap();
    }
    (dir, Opencode::en(path))
}

#[test]
fn hijas_lists_direct_children_only() {
    let (_dir, oc) = store();
    assert_eq!(hijas(&oc, "ses-dev"), vec!["ses-hija".to_string()]);
    assert_eq!(hijas(&oc, "ses-hija"), vec!["ses-nieta".to_string()]);
    assert!(hijas(&oc, "ses-nieta").is_empty());
    assert!(hijas(&oc, "ses-otra").is_empty());
    assert!(hijas(&oc, "").is_empty());
}

#[test]
fn arbol_lists_children_and_grandchildren_but_no_outsider() {
    let (_dir, oc) = store();
    assert_eq!(
        arbol_sesiones(&oc, "ses-dev"),
        vec![
            "ses-dev".to_string(),
            "ses-hija".to_string(),
            "ses-nieta".to_string()
        ]
    );
    assert_eq!(
        arbol_sesiones(&oc, "ses-otra"),
        vec!["ses-otra".to_string()]
    );
}

#[test]
fn detener_arbol_interrupts_descendants_without_any_run_process() {
    let (_dir, oc) = store();
    let llamadas = RefCell::new(Vec::new());
    let en_turno = RefCell::new(HashSet::from([
        "ses-dev".to_string(),
        "ses-hija".to_string(),
        "ses-nieta".to_string(),
        "ses-otra".to_string(),
    ]));
    let fuera = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            // The service double stops the turn it interrupts.
            en_turno.borrow_mut().remove(s);
            Ok(())
        },
        &|s| en_turno.borrow().contains(s),
    )
    .unwrap();
    assert_eq!(
        fuera,
        vec![
            "ses-dev".to_string(),
            "ses-hija".to_string(),
            "ses-nieta".to_string()
        ]
    );
    // Interrupts go leaves-first; the returned list stays root-first.
    assert_eq!(
        llamadas.borrow().clone(),
        vec![
            "ses-nieta".to_string(),
            "ses-hija".to_string(),
            "ses-dev".to_string()
        ]
    );
}

#[test]
fn a_session_still_busy_after_interrupt_fails_with_repite() {
    let (_dir, oc) = store();
    let llamadas = RefCell::new(Vec::new());
    let err = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            Ok(())
        },
        &|_| true,
    )
    .unwrap_err();
    assert!(err.contains("ses-hija"), "{err}");
    assert!(err.contains("ses-nieta"), "{err}");
    assert!(err.contains("repite"), "{err}");
    assert!(!err.contains("ses-otra"), "{err}");
    // Exactly three leaves-first passes, then the refusal.
    let una_pasada = ["ses-nieta", "ses-hija", "ses-dev"];
    let mut esperadas = Vec::new();
    for _ in 0..3 {
        esperadas.extend(una_pasada.iter().map(|s| s.to_string()));
    }
    assert_eq!(llamadas.borrow().clone(), esperadas);
}

#[test]
fn a_child_interrupt_that_reactivates_its_parent_still_stops_in_one_pass() {
    let (_dir, oc) = store();
    let llamadas = RefCell::new(Vec::new());
    let en_turno = RefCell::new(HashSet::from([
        "ses-dev".to_string(),
        "ses-hija".to_string(),
        "ses-nieta".to_string(),
    ]));
    let fuera = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            en_turno.borrow_mut().remove(s);
            // The child result lands on the waiting parent: its turn resumes.
            if s == "ses-hija" {
                en_turno.borrow_mut().insert("ses-dev".to_string());
            }
            Ok(())
        },
        &|s| en_turno.borrow().contains(s),
    )
    .unwrap();
    assert_eq!(
        fuera,
        vec![
            "ses-dev".to_string(),
            "ses-hija".to_string(),
            "ses-nieta".to_string()
        ]
    );
    assert_eq!(
        llamadas.borrow().clone(),
        vec![
            "ses-nieta".to_string(),
            "ses-hija".to_string(),
            "ses-dev".to_string()
        ]
    );
    assert!(en_turno.borrow().is_empty());
}

#[test]
fn retry_passes_reinterrupt_only_the_still_busy_leaves_first() {
    let (_dir, oc) = store();
    let llamadas = RefCell::new(Vec::new());
    let en_turno = RefCell::new(HashSet::from([
        "ses-dev".to_string(),
        "ses-hija".to_string(),
        "ses-nieta".to_string(),
    ]));
    // The root survives its first interrupt and stops on the second one.
    let veces_dev = RefCell::new(0usize);
    let fuera = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            if s == "ses-dev" {
                *veces_dev.borrow_mut() += 1;
                if *veces_dev.borrow() >= 2 {
                    en_turno.borrow_mut().remove(s);
                }
            } else {
                en_turno.borrow_mut().remove(s);
            }
            Ok(())
        },
        &|s| en_turno.borrow().contains(s),
    )
    .unwrap();
    assert_eq!(fuera.len(), 3);
    assert_eq!(
        llamadas.borrow().clone(),
        vec![
            "ses-nieta".to_string(),
            "ses-hija".to_string(),
            "ses-dev".to_string(),
            "ses-dev".to_string()
        ]
    );
}

/// The interrupted child's result reactivates the parent only after a delay:
/// the double lands the resumption on the second busy-check after the child
/// interrupt (its tick for the pause between interrupt and verify), never on
/// wall-clock time. An immediate root-first sweep judges the root on the
/// first check and sails through; the post-pause leaves-first sweep judges
/// the root last and catches the resumption.
#[test]
fn a_parent_reactivated_after_the_pause_is_seen_and_stopped_by_one_call() {
    let (_dir, oc) = store();
    let llamadas = RefCell::new(Vec::new());
    let en_turno = RefCell::new(HashSet::from([
        "ses-dev".to_string(),
        "ses-hija".to_string(),
        "ses-nieta".to_string(),
    ]));
    let pendiente = RefCell::new(None::<usize>);
    let fuera = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            en_turno.borrow_mut().remove(s);
            if s == "ses-hija" {
                *pendiente.borrow_mut() = Some(2);
            }
            Ok(())
        },
        &|s| {
            let aterriza = {
                let mut p = pendiente.borrow_mut();
                match p.as_mut() {
                    Some(t) => {
                        *t -= 1;
                        *t == 0
                    }
                    None => false,
                }
            };
            if aterriza {
                *pendiente.borrow_mut() = None;
                en_turno.borrow_mut().insert("ses-dev".to_string());
            }
            en_turno.borrow().contains(s)
        },
    )
    .unwrap();
    assert_eq!(
        fuera,
        vec![
            "ses-dev".to_string(),
            "ses-hija".to_string(),
            "ses-nieta".to_string()
        ]
    );
    assert!(
        !en_turno.borrow().contains("ses-dev"),
        "the parent resumed after detener_arbol returned Ok"
    );
    assert_eq!(
        llamadas.borrow().clone(),
        vec![
            "ses-nieta".to_string(),
            "ses-hija".to_string(),
            "ses-dev".to_string(),
            "ses-dev".to_string()
        ]
    );
}

#[test]
fn an_unreadable_store_still_targets_the_receipt_session() {
    let dir = tempfile::tempdir().unwrap();
    let oc = Opencode::en(dir.path().join("falta.db"));
    assert_eq!(arbol_sesiones(&oc, "ses-dev"), vec!["ses-dev".to_string()]);
    let llamadas = RefCell::new(Vec::new());
    let fuera = detener_arbol(
        &oc,
        "ses-dev",
        &|s| {
            llamadas.borrow_mut().push(s.to_string());
            Ok(())
        },
        &|_| false,
    )
    .unwrap();
    assert_eq!(fuera, vec!["ses-dev".to_string()]);
    assert_eq!(llamadas.borrow().clone(), fuera);
}
