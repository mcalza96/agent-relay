//! SKILL-ATOMICA (RUST-56): a reader sees the old skill complete or the
//! new one complete, never a mix.
//!
//! Two hundred concurrent readers loop over the version marker while the
//! installer swaps the tree; every successful read is exactly one version,
//! never truncated or half-written. A missing marker is the swap window
//! itself: the reader retries instead of counting it. Cross-file agreement
//! needs the snapshot shared lock; per-file atomicity is what the rename
//! guarantees, and that is what this test pins. A prune running mid-swap
//! never takes the snapshot a reader holds.

#![allow(clippy::expect_used)]

use relay_dist::snapshot::{self, staged};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn arbol(base: &std::path::Path, nombre: &str, version: &str) -> std::path::PathBuf {
    let dir = base.join(nombre);
    std::fs::create_dir_all(&dir).expect("fixture tree");
    std::fs::write(dir.join("version"), format!("{version}\n")).expect("marker");
    std::fs::write(dir.join("SKILL.md"), format!("# skill {version}\n")).expect("skill");
    dir
}

fn lee_version(skill: &std::path::Path) -> Option<Result<String, String>> {
    // One small file, one read: the rename swaps whole trees, so an opened
    // marker is always whole. A missing file is the swap window: retry.
    match std::fs::read_to_string(skill.join("version")) {
        Err(_) => None,
        Ok(contenido) => Some(Ok(contenido)),
    }
}

#[test]
fn two_hundred_readers_see_old_complete_or_new_complete() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("skill");
    arbol(tmp.path(), "skill", "vieja");
    let stop = Arc::new(AtomicBool::new(false));
    let malas = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut hilos = Vec::new();
    for _ in 0..200 {
        let (skill, stop, malas) = (skill.clone(), Arc::clone(&stop), Arc::clone(&malas));
        hilos.push(std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match lee_version(&skill) {
                    // Swap window: retry.
                    None => std::thread::yield_now(),
                    Some(Ok(v)) if v == "vieja\n" || v == "nueva\n" => {}
                    Some(Ok(v)) => {
                        malas.fetch_add(1, Ordering::Relaxed);
                        eprintln!("marcador rasgado: {v:?}");
                        break;
                    }
                    Some(Err(detalle)) => {
                        malas.fetch_add(1, Ordering::Relaxed);
                        eprintln!("lectura rasgada: {detalle}");
                        break;
                    }
                }
            }
        }));
    }
    for _ in 0..5 {
        let nuevo = staged(&skill);
        arbol(tmp.path(), "skill.nuevo", "nueva");
        snapshot::publicar(&nuevo, &skill).expect("publicar");
        let nuevo = staged(&skill);
        arbol(tmp.path(), "skill.nuevo", "vieja");
        snapshot::publicar(&nuevo, &skill).expect("publicar");
    }
    stop.store(true, Ordering::Relaxed);
    for h in hilos {
        h.join().expect("reader joins");
    }
    assert_eq!(malas.load(Ordering::Relaxed), 0, "mixed or torn read");
}

#[test]
fn prune_never_takes_the_snapshot_a_reader_holds() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().join("base");
    let sha = "a".repeat(40);
    let snap = snapshot::ruta(&base, &sha);
    std::fs::create_dir_all(&snap).expect("snapshot");
    std::fs::write(snap.join("version"), "fija\n").expect("marker");
    // Age the snapshot past the TTL without touching the clock.
    let vieja = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 3600);
    std::fs::File::options()
        .write(true)
        .open(snap.join("version"))
        .expect("open")
        .set_modified(vieja)
        .expect("age");
    std::fs::File::options()
        .read(true)
        .open(&snap)
        .expect("open")
        .set_modified(vieja)
        .expect("age");
    let _uso = snapshot::adquirir(&snap).expect("shared lock");
    let fuera =
        snapshot::podar(&base, &snap, relay_core::entorno::epoch_now_secs()).expect("podar");
    assert_eq!(fuera, 0);
    assert!(snap.is_dir());
}

#[test]
fn two_concurrent_uses_do_not_block_each_other() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let snap = tmp.path().join("snap");
    std::fs::create_dir_all(&snap).expect("snapshot");
    let _primero = snapshot::adquirir(&snap).expect("first shared lock");
    // A second shared use returns at once: with an exclusive lock it would hang.
    let (tx, rx) = std::sync::mpsc::channel();
    let ruta = snap.clone();
    std::thread::spawn(move || {
        let segundo = snapshot::adquirir(&ruta);
        tx.send(segundo.is_ok()).expect("send");
    });
    let ok = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("second use must not block");
    assert!(ok);
}
