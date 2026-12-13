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
    assert_eq!(llamadas.borrow().clone(), fuera);
}

#[test]
fn a_session_still_busy_after_interrupt_fails_with_repite() {
    let (_dir, oc) = store();
    let err = detener_arbol(&oc, "ses-dev", &|_| Ok(()), &|_| true).unwrap_err();
    assert!(err.contains("ses-hija"), "{err}");
    assert!(err.contains("ses-nieta"), "{err}");
    assert!(err.contains("repite"), "{err}");
    assert!(!err.contains("ses-otra"), "{err}");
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
