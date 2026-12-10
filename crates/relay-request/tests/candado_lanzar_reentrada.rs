//! CANDADO-LANZAR-REENTRADA: the launch lock is reentrancy-safe. A second
//! take in this process fails at once, dropping the guard frees a retake,
//! `actualizar_con` projects under a held guard, and another descriptor
//! still waits while the guard is held.

use relay_request::lineas_descarte::{candado_lanzar, GuardiaLanzar};
use relay_request::recibo_escritor::{actualizar_con, Cambio};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The reentrancy counter is process-wide, so these tests take a process
/// turn one at a time.
static TURNO: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turno() -> std::sync::MutexGuard<'static, ()> {
    match TURNO.lock() {
        Ok(guardia) => guardia,
        Err(e) => panic!("test turn: {e}"),
    }
}

fn tempdir() -> tempfile::TempDir {
    match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(e) => panic!("tempdir: {e}"),
    }
}

fn take(root: &Path) -> GuardiaLanzar {
    match candado_lanzar(root) {
        Ok(guardia) => guardia,
        Err(e) => panic!("candado_lanzar: {e}"),
    }
}

fn cambio_retenido() -> Cambio {
    Cambio {
        datos: json!({"retenido": "m"})
            .as_object()
            .cloned()
            .unwrap_or_default(),
        ..Cambio::default()
    }
}

fn lock_path(root: &Path) -> PathBuf {
    root.join(".lanzar").join(".lanzar.lock")
}

fn open_lock(ruta: &Path) -> std::fs::File {
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta)
    {
        Ok(archivo) => archivo,
        Err(e) => panic!("open {}: {e}", ruta.display()),
    }
}

fn write_receipt(root: &Path) {
    if std::fs::create_dir_all(root.join(".lanzar")).is_err() {
        panic!("create .lanzar");
    }
    let recibo = json!({"id": "P-1", "status": "delivered", "commit": "a".repeat(40)});
    if std::fs::write(root.join(".lanzar/P-1.delivery"), recibo.to_string()).is_err() {
        panic!("write receipt");
    }
}

fn read_receipt(root: &Path) -> Value {
    std::fs::read_to_string(root.join(".lanzar/P-1.delivery"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

#[test]
fn a_second_take_in_this_process_fails_at_once() {
    let _turno = turno();
    let dir = tempdir();
    let base = dir.path().to_path_buf();
    let _guardia = take(&base);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(candado_lanzar(&base));
    });
    let segundo = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(segundo) => segundo,
        Err(_) => panic!("the second take blocked instead of failing"),
    };
    assert!(
        segundo.is_err_and(|e| e == "candado_lanzar: ya tomado por este proceso; pasa el guardia"),
        "the second take fails with the reentrancy error",
    );
}

#[test]
fn releasing_the_guard_frees_a_retake() {
    let _turno = turno();
    let dir = tempdir();
    let base = dir.path();
    {
        let _guardia = take(base);
    }
    assert!(
        candado_lanzar(base).is_ok(),
        "dropping the guard frees a retake"
    );
}

#[test]
fn actualizar_con_writes_the_receipt_under_the_held_guard() {
    let _turno = turno();
    let dir = tempdir();
    let base = dir.path();
    write_receipt(base);
    let guardia = take(base);
    let hecho = actualizar_con(&guardia, base, "P-1", &cambio_retenido(), "test");
    assert!(hecho.is_ok(), "{hecho:?}");
    let vigente = read_receipt(base);
    assert_eq!(
        (vigente["retenido"].clone(), vigente["status"].clone()),
        (json!("m"), json!("delivered")),
    );
    drop(guardia);
}

#[test]
fn another_descriptor_still_waits_while_the_guard_is_held() {
    let _turno = turno();
    let dir = tempdir();
    let base = dir.path().to_path_buf();
    let guardia = take(&base);
    let ruta = lock_path(&base);
    // A sibling descriptor cannot grab the flock while the guard holds it.
    let otro = open_lock(&ruta);
    assert!(
        otro.try_lock().is_err(),
        "the flock stays exclusive under the guard"
    );
    drop(otro);
    // A raw blocking take (what another process does) waits for the guard.
    let (tx, rx) = std::sync::mpsc::channel();
    let sonda = ruta.clone();
    std::thread::spawn(move || {
        let archivo = open_lock(&sonda);
        if archivo.lock().is_ok() {
            let _ = tx.send(());
        }
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "another process must wait while the guard is held"
    );
    drop(guardia);
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(()) => {}
        Err(_) => panic!("the waiter never got the lock after release"),
    }
    let libre = open_lock(&ruta);
    assert!(
        libre.try_lock().is_ok(),
        "dropping the guard frees the flock"
    );
}
