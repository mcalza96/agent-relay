//! DETENER-SESION-SERVICIO: stopping a service dev stops its whole session
//! tree through the receipt's session, even with no `opencode run` process.
//!
//! The fixture is a throwaway opencode store: a dev with a child and a
//! grandchild (`parent_id` chain, all busy) plus an unrelated busy session.
//! `detener_arbol` drives an injected interrupt (the service double), so no
//! process table is involved at all.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_harness::sesion::{
    arbol_sesiones, detener_arbol, detener_opencode_con, hijas, raices_bajo, ObservarSesion,
    Opencode,
};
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

/// DETENER-ABORTA-SESION criterion 4: a busy service session with no
/// `opencode run` process (the client already died) is aborted through
/// the interrupt and the stop waits for it — and for its background shell
/// child, whose completion would otherwise re-prompt the session into a
/// new turn after the first interrupt. The double's shell survives the
/// first kill and lands its result on the interrupted session (busy
/// again); only the second pass, shell dead, proves the stop.
#[test]
fn a_busy_service_session_with_a_shell_child_is_aborted_and_awaited() {
    let (dir, oc) = store();
    let ruta = dir.path().join("opencode.db");
    let vivo = RefCell::new(true);
    let muertes = RefCell::new(0usize);
    let interrupciones = RefCell::new(Vec::<String>::new());
    let fijar = |busy: i64, idle: i64| {
        let db = Connection::open(&ruta).unwrap();
        db.execute(
            "update session_v2 set time_busy=?1, time_idle=?2 where id='ses-dev'",
            rusqlite::params![busy, idle],
        )
        .unwrap();
    };
    detener_opencode_con(
        &oc,
        "ses-dev",
        &|s| {
            interrupciones.borrow_mut().push(s.to_string());
            // The double stops the turn it interrupts.
            let db = Connection::open(&ruta).unwrap();
            db.execute("update session_v2 set time_idle=time_busy where id=?1", [s])
                .unwrap();
            Ok(())
        },
        &|| None,
        &|| {
            if *vivo.borrow() {
                // The shell's result lands on the idle session: busy again.
                fijar(40, 30);
                Some(vec![99])
            } else {
                Some(Vec::new())
            }
        },
        &|pid| {
            assert_eq!(pid, 99);
            *muertes.borrow_mut() += 1;
            if *muertes.borrow() >= 2 {
                *vivo.borrow_mut() = false;
            }
        },
        &|| Vec::new(),
    )
    .unwrap();
    assert!(!*vivo.borrow(), "the shell child is dead");
    assert!(
        *muertes.borrow() >= 2,
        "the stop waited out the surviving shell: {} kills",
        muertes.borrow()
    );
    assert!(
        !interrupciones.borrow().is_empty(),
        "the busy session was interrupted through the harness"
    );
    assert!(
        matches!(
            oc.estado("ses-dev"),
            Ok(relay_harness::sesion::Estado::Inactiva)
        ),
        "the session reads idle only at the end"
    );
}

/// Fail-closed (criterion 2): with no readable store the stop cannot be
/// proven, however quiet the doubles look.
#[test]
fn without_a_store_the_stop_is_unproven() {
    let dir = tempfile::tempdir().unwrap();
    let oc = Opencode::en(dir.path().join("falta.db"));
    let err = detener_opencode_con(
        &oc,
        "ses-dev",
        &|_| Ok(()),
        &|| None,
        &|| Some(Vec::new()),
        &|_| {},
        &|| Vec::new(),
    )
    .unwrap_err();
    assert!(err.contains("no comprobable"), "{err}");
    assert!(err.contains("repite"), "{err}");
}

fn fila(
    pid: u32,
    ppid: u32,
    cwd: &str,
    cmdline: &[&str],
    zombie: bool,
) -> relay_core::proceso::ProcesoInfo {
    relay_core::proceso::ProcesoInfo {
        pid,
        ppid,
        name: cmdline.first().copied().unwrap_or("x").to_string(),
        exe: std::path::PathBuf::new(),
        cmdline: cmdline.iter().map(|s| s.to_string()).collect(),
        cwd: std::path::PathBuf::from(cwd),
        environ: Vec::new(),
        cpu_percent: None,
        rss_bytes: 0,
        start_time: 0,
        zombie,
    }
}

/// `raices_bajo`: only the topmost shell trees under the worktree stop;
/// the shared serve, our own chain and descendants, zombies and outsiders
/// never do.
#[test]
fn raices_bajo_toma_solo_las_raices_del_worktree() {
    let tabla = vec![
        fila(100, 1, "/wt", &["zsh", "-c", "sleep"], false),
        fila(101, 100, "/wt/sub", &["sleep"], false),
        fila(102, 1, "/otro", &["zsh"], false),
        fila(103, 1, "/wt", &["opencode", "serve"], false),
        fila(104, 102, "/wt", &["cargo", "test"], false),
        fila(106, 1, "/wt", &["zombie"], true),
        fila(200, 1, "/wt", &["relay", "detener"], false),
        fila(201, 200, "/wt", &["curl"], false),
    ];
    assert_eq!(
        raices_bajo(&tabla, std::path::Path::new("/wt"), 200),
        vec![100, 104]
    );
}

/// `raices_bajo`: the stopper's sibling under a shared parent (cwd in the
/// worktree) is still a root; only the stopper, its ancestors and its own
/// descendants are excluded.
#[test]
fn raices_bajo_no_excluye_hermanos_del_detenedor() {
    let tabla = vec![
        fila(90, 1, "/", &["shell-padre"], false),
        fila(200, 90, "/wt", &["relay", "detener"], false),
        fila(201, 200, "/wt", &["curl"], false),
        fila(300, 90, "/wt", &["zsh", "-c", "work"], false),
        fila(301, 300, "/wt/sub", &["sleep"], false),
    ];
    assert_eq!(
        raices_bajo(&tabla, std::path::Path::new("/wt"), 200),
        vec![300]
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
