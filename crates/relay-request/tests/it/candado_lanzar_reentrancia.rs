//! CANDADO-LANZAR-REENTRADA: the launch lock is reentry-safe. A second take
//! in the same process fails at once (macOS `flock` on two descriptors of
//! one process would block forever); releasing and retaking works;
//! `actualizar_con` writes under a held guard; another process still waits.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_request::candado::candado_lanzar;
use relay_request::recibo_escritor::{actualizar_con, Cambio};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The guard is process-global: tests in this file take it one at a time.
static SERIE: Mutex<()> = Mutex::new(());

/// `root/.lanzar/<id>.delivery` with `status`.
fn recibo(root: &Path, id: &str, status: &str) {
    let lanzar = root.join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    std::fs::write(
        lanzar.join(format!("{id}.delivery")),
        json!({"id": id, "status": status, "commit": "c0"}).to_string(),
    )
    .unwrap();
}

/// The projected receipt read back from the table (FUENTE-UNICA-R4: the
/// projector writes no compat file any more).
fn leer(root: &Path, id: &str) -> serde_json::Value {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    relay_log::mostrar_recibo(&base, root, &pid)
        .unwrap()
        .expect("projected receipt row")
}

/// The second take in the same process is an instant `Err`, not a hang: it
/// runs in a thread joined with a 5 s bound, so a blocking regression fails
/// the test instead of hanging the suite.
#[test]
fn a_second_take_in_the_same_process_fails_at_once() {
    let _serie = SERIE.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root: PathBuf = dir.path().to_path_buf();
    let _guardia = candado_lanzar(&root).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(candado_lanzar(&root));
    });
    let segundo = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the second take must answer within 5 s");
    assert!(segundo.is_err_and(|e| e.contains("ya tomado por este proceso")));
}

/// Releasing the guard frees the lock: taking it again works.
#[test]
fn releasing_and_retaking_the_lock_works() {
    let _serie = SERIE.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    {
        let _guardia = candado_lanzar(root).unwrap();
    }
    assert!(candado_lanzar(root).is_ok());
}

/// `actualizar_con` writes the receipt while the guard is held: no new lock,
/// no block.
#[test]
fn actualizar_con_writes_under_the_held_guard() {
    let _serie = SERIE.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let id = "T-9--PM-t--007";
    recibo(root, id, "delivered");
    let guardia = candado_lanzar(root).unwrap();
    let cambio = Cambio {
        a: Some("discarded".into()),
        datos: [("motivo".to_string(), json!("ya no"))]
            .into_iter()
            .collect(),
        ..Cambio::default()
    };
    let hecho = actualizar_con(&guardia, root, id, &cambio, "descartar").unwrap();
    assert_eq!(hecho["status"], "discarded");
    assert_eq!(leer(root, id)["status"], "discarded");
}

/// Cross-process exclusion is intact: while this process holds the lock, a
/// child process taking it waits; once released, the child proceeds. The
/// child is this same test binary running one test (`--exact`), so no
/// external interpreter is needed.
#[test]
fn another_process_still_waits_for_the_lock() {
    let _serie = SERIE.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let marca = root.join(".lanzar").join("tomado-por-hijo");
    let guardia = candado_lanzar(&root).unwrap();
    let mut hijo = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("candado_lanzar_reentrancia::lock_child_takes_the_lock_after_release")
        .arg("--exact")
        .arg("--nocapture")
        .env("RELAY_CANDADO_CHILD_ROOT", &root)
        .env("RELAY_CANDADO_CHILD_MARK", &marca)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        !marca.exists(),
        "the child must wait while the lock is held"
    );
    drop(guardia);
    let limite = std::time::Instant::now() + Duration::from_secs(10);
    let salida = loop {
        if let Some(salida) = hijo.try_wait().unwrap() {
            break salida;
        }
        assert!(
            std::time::Instant::now() < limite,
            "the child must proceed once released"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(salida.success());
    assert!(marca.exists(), "the child takes the lock after release");
}

/// Child side of `another_process_still_waits_for_the_lock`: takes the lock
/// (blocking until the parent releases it), touches the mark file, exits.
/// A plain suite run without the env var is a no-op pass.
#[test]
fn lock_child_takes_the_lock_after_release() {
    let (Ok(root), Ok(mark)) = (
        std::env::var("RELAY_CANDADO_CHILD_ROOT"),
        std::env::var("RELAY_CANDADO_CHILD_MARK"),
    ) else {
        return;
    };
    let _guardia = candado_lanzar(Path::new(&root)).unwrap();
    std::fs::write(PathBuf::from(mark), "tomado").unwrap();
}
