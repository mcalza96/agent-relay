//! RESOURCES-SLOTS criteria 1 and 3 over the slot locks.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::ranuras::{es_pesado, limite_maquina, take_slot, take_slot_como, try_take_slot};
use std::path::Path;
use std::time::{Duration, Instant};

fn contar_marcas(dir: &Path, prefix: &str) -> usize {
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
                .count()
        })
        .unwrap_or(0)
}

fn esperar_marcas(dir: &Path, prefix: &str, n: usize) {
    let limite = Instant::now() + Duration::from_secs(10);
    while contar_marcas(dir, prefix) < n {
        assert!(
            Instant::now() < limite,
            "markers {prefix} never reached {n}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn prefijos(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| (*s).to_string()).collect()
}

fn args(a: &[&str]) -> Vec<String> {
    prefijos(a)
}

// Criterion 1: with limit N, the N+1-th heavy command waits until one exits.
#[test]
fn the_slot_past_the_limit_waits_until_a_holder_exits() {
    let dir = tempfile::tempdir().unwrap();
    let primera = take_slot(dir.path(), 1, Duration::from_millis(10), &mut |_| {}).unwrap();
    let ruta = dir.path().to_path_buf();
    let hilo = std::thread::spawn(move || {
        let mut esperó = false;
        let inicio = Instant::now();
        let r = take_slot(&ruta, 1, Duration::from_millis(10), &mut |n| {
            assert_eq!(n, 1);
            esperó = true;
        })
        .unwrap();
        (esperó, inicio.elapsed(), r.indice)
    });
    std::thread::sleep(Duration::from_millis(150));
    drop(primera);
    let (esperó, tardó, indice) = hilo.join().unwrap();
    assert!(esperó, "the second taker must announce its wait");
    assert!(tardó >= Duration::from_millis(100));
    assert_eq!(indice, 0);
}

#[test]
fn two_slots_hold_two_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let a = take_slot(dir.path(), 2, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    })
    .unwrap();
    let b = take_slot(dir.path(), 2, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    })
    .unwrap();
    assert_ne!(a.indice, b.indice);
}

// The non-blocking take: a free slot is taken at once, a busy one gives up
// instead of waiting (a precheck without capacity queues and lets the gate run).
#[test]
fn try_take_slot_never_waits() {
    let dir = tempfile::tempdir().unwrap();
    let a = try_take_slot(dir.path(), 1).unwrap();
    assert!(try_take_slot(dir.path(), 1).is_none());
    drop(a);
    assert!(try_take_slot(dir.path(), 1).is_some());
}

// GATE-PRIORIDAD-RANURA: a gate waiting for a slot keeps the next free one;
// the non-blocking take gives up instead of competing with it.
#[test]
fn try_take_slot_yields_to_a_waiting_gate() {
    let dir = tempfile::tempdir().unwrap();
    let marca = dir
        .path()
        .join(format!(".espera-gate-{}-0", std::process::id()));
    std::fs::write(&marca, "").unwrap();
    assert!(try_take_slot(dir.path(), 4).is_none());
    std::fs::remove_file(&marca).unwrap();
    assert!(try_take_slot(dir.path(), 4).is_some());
}

// GATE-PRIORIDAD-RANURA: with one slot held, a waiting gate takes the freed
// slot before a waiting dev, and the dev still announces its wait.
#[test]
fn a_waiting_gate_takes_the_freed_slot_before_a_waiting_dev() {
    use std::sync::{Arc, Barrier, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let primera = take_slot(dir.path(), 1, Duration::from_millis(10), &mut |_| {}).unwrap();
    let ruta = dir.path().to_path_buf();
    let listos = Arc::new(Barrier::new(3));
    let orden: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let esperar = |gate: bool,
                   nombre: &'static str,
                   listos: Arc<Barrier>,
                   orden: Arc<Mutex<Vec<&'static str>>>,
                   ruta: std::path::PathBuf| {
        std::thread::spawn(move || {
            listos.wait();
            let mut espero = false;
            let r = take_slot_como(&ruta, 1, gate, Duration::from_millis(10), &mut |_| {
                espero = true;
            })
            .unwrap();
            orden.lock().unwrap().push(nombre);
            assert!(espero, "{nombre} must announce its wait");
            drop(r);
        })
    };
    let dev = esperar(
        false,
        "dev",
        Arc::clone(&listos),
        Arc::clone(&orden),
        ruta.clone(),
    );
    let gate = esperar(
        true,
        "gate",
        Arc::clone(&listos),
        Arc::clone(&orden),
        ruta.clone(),
    );
    listos.wait();
    // Both waiters run before the holder frees the slot: the gate's marker
    // is on disk, so the dev yields the freed slot to it.
    let limite = Instant::now() + Duration::from_secs(10);
    let hay_marca = || {
        dir.path()
            .read_dir()
            .map(|d| {
                d.flatten()
                    .any(|e| e.file_name().to_string_lossy().starts_with(".espera-gate-"))
            })
            .unwrap_or(false)
    };
    while !hay_marca() {
        assert!(Instant::now() < limite, "the gate never announced its wait");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    drop(primera);
    dev.join().unwrap();
    gate.join().unwrap();
    assert_eq!(
        orden.lock().unwrap().as_slice(),
        ["gate", "dev"],
        "the freed slot goes to the gate first"
    );
}

// GATE-PRIORIDAD-RANURA: with no gate waiting, devs use every slot.
#[test]
fn without_a_waiting_gate_two_devs_use_both_slots() {
    let dir = tempfile::tempdir().unwrap();
    let a = take_slot_como(dir.path(), 2, false, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    })
    .unwrap();
    let b = take_slot_como(dir.path(), 2, false, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    })
    .unwrap();
    assert_ne!(a.indice, b.indice);
}

// GATE-PRIORIDAD-RANURA: a stale marker of a dead waiter never blocks a dev.
#[test]
fn a_stale_gate_marker_never_blocks_a_dev() {
    let dir = tempfile::tempdir().unwrap();
    // A surely-dead pid: the marker names a waiter nothing holds.
    let pid: i32 = 2_000_000_000;
    assert!(
        !relay_core::proceso::viva(pid),
        "the stale-marker pid must be dead"
    );
    std::fs::write(dir.path().join(format!(".espera-gate-{pid}-0")), "").unwrap();
    let mut espero = false;
    let r = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
        espero = true;
    })
    .unwrap();
    assert!(
        !espero,
        "no live gate waits, the dev takes the slot at once"
    );
    assert_eq!(r.indice, 0);
    assert!(
        !dir.path().join(format!(".espera-gate-{pid}-0")).exists(),
        "the stale marker is swept"
    );
}

// RANURA-POR-LLEGADA: with one slot and two devs waiting, the freed slot
// goes to the one that arrived first, and a newcomer queues behind both.
#[test]
fn devs_take_the_freed_slot_in_arrival_order_and_a_newcomer_queues_behind() {
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let holder = take_slot(dir.path(), 1, Duration::from_millis(10), &mut |_| {}).unwrap();
    let ruta = dir.path().to_path_buf();
    let orden: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let esperar = |nombre: &'static str, orden: Arc<Mutex<Vec<&'static str>>>| {
        let ruta = ruta.clone();
        std::thread::spawn(move || {
            let r =
                take_slot_como(&ruta, 1, false, Duration::from_millis(10), &mut |_| {}).unwrap();
            orden.lock().unwrap().push(nombre);
            drop(r);
        })
    };
    let first = esperar("first", Arc::clone(&orden));
    esperar_marcas(dir.path(), ".espera-dev-", 1);
    let second = esperar("second", Arc::clone(&orden));
    esperar_marcas(dir.path(), ".espera-dev-", 2);
    drop(holder);
    let third = esperar("third", Arc::clone(&orden));
    first.join().unwrap();
    second.join().unwrap();
    third.join().unwrap();
    assert_eq!(
        orden.lock().unwrap().as_slice(),
        ["first", "second", "third"],
        "the freed slot follows arrival order"
    );
}

// RANURA-POR-LLEGADA: a dead dev waiter that arrived first is swept and
// never blocks the next dev.
#[test]
fn a_dead_dev_marker_from_an_earlier_waiter_never_blocks_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let pid: i32 = 2_000_000_000;
    assert!(
        !relay_core::proceso::viva(pid),
        "the stale-marker pid must be dead"
    );
    let marca = dir.path().join(format!(".espera-dev-{pid}-1-0"));
    std::fs::write(&marca, "").unwrap();
    let mut espero = false;
    let r = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
        espero = true;
    })
    .unwrap();
    assert!(
        !espero,
        "no live waiter ahead, the dev takes the slot at once"
    );
    assert_eq!(r.indice, 0);
    assert!(!marca.exists(), "the stale marker is swept");
}

// RANURA-POR-LLEGADA: a waiter whose marker cannot be written still waits,
// only without order: it queues behind the marked waiter ahead of it.
#[cfg(unix)]
#[test]
fn a_waiter_whose_marker_cannot_be_written_waits_without_order() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    let dir = tempfile::tempdir().unwrap();
    let holder = take_slot(dir.path(), 1, Duration::from_millis(10), &mut |_| {}).unwrap();
    let marca = dir
        .path()
        .join(format!(".espera-dev-{}-1-99", std::process::id()));
    std::fs::write(&marca, "").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    drop(holder);
    let ruta = dir.path().to_path_buf();
    let (tx, rx) = mpsc::channel();
    let hilo = std::thread::spawn(move || {
        let r = take_slot_como(&ruta, 1, false, Duration::from_millis(10), &mut |_| {}).unwrap();
        let _ = tx.send(r.indice);
    });
    let temprano = rx.recv_timeout(Duration::from_millis(300));
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        temprano.is_err(),
        "the unmarked waiter must queue behind the marked one"
    );
    std::fs::remove_file(&marca).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), 0);
    hilo.join().unwrap();
}

// RANURA-POR-LLEGADA: the wait marker is removed on an error return too.
#[test]
fn wait_marker_is_removed_on_the_error_return() {
    let dir = tempfile::tempdir().unwrap();
    // Slot 0 cannot be opened as a file, so the first attempt errors.
    std::fs::create_dir(dir.path().join("slot-0.lock")).unwrap();
    let r = take_slot_como(dir.path(), 2, false, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    });
    assert!(r.is_err());
    assert_eq!(
        contar_marcas(dir.path(), ".espera-dev-"),
        0,
        "no wait marker survives the error return"
    );
}

// RANURA-POR-LLEGADA round 1: with limite=1 and slot-0 unopenable, the
// probe error must return at once (no wait, no marker left), not sleep
// forever behind a `libres == 0` that never beats `ahead`.
#[test]
fn slot_open_error_with_limit_one_returns_err_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("slot-0.lock")).unwrap();
    let inicio = Instant::now();
    let r = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    });
    assert!(r.is_err());
    assert!(
        inicio.elapsed() < Duration::from_secs(5),
        "the open error must return without sleeping"
    );
    assert_eq!(
        contar_marcas(dir.path(), ".espera-dev-"),
        0,
        "no wait marker survives the error return"
    );
}

// Same, with an earlier live waiter ahead: the probe error still returns
// at once instead of sleeping behind the waiter forever.
#[test]
fn slot_open_error_with_a_waiter_ahead_returns_err_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("slot-0.lock")).unwrap();
    let marca_previa = dir
        .path()
        .join(format!(".espera-dev-{}-1-99", std::process::id()));
    std::fs::write(&marca_previa, "").unwrap();
    let inicio = Instant::now();
    let r = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
        panic!("no wait")
    });
    assert!(r.is_err());
    assert!(
        inicio.elapsed() < Duration::from_secs(5),
        "the open error must return without sleeping"
    );
    assert_eq!(
        contar_marcas(dir.path(), ".espera-dev-"),
        1,
        "only the previous waiter's marker remains; ours is removed"
    );
}

// Criterion 3: only declared prefixes are heavy.
#[test]
fn only_declared_prefixes_are_heavy() {
    let p = prefijos(&["build", "test", "nextest run"]);
    assert!(es_pesado(&p, &args(&["build", "-q", "-p", "x"])));
    assert!(es_pesado(&p, &args(&["nextest", "run", "--workspace"])));
    assert!(!es_pesado(&p, &args(&["fmt", "--check"])));
    assert!(!es_pesado(&p, &args(&["nextest", "list"])));
    assert!(!es_pesado(&p, &args(&[])));
    assert!(
        es_pesado(&prefijos(&[""]), &args(&["anything"])),
        "a bare program is always heavy"
    );
}

#[test]
fn the_machine_limit_comes_from_config_or_half_the_cores() {
    let maquina = tempfile::tempdir().unwrap();
    assert!(limite_maquina(maquina.path()) >= 1);
    std::fs::write(
        maquina.path().join("config.toml"),
        "[topes]\ngate_concurrencia = 1\n\n[resources]\nheavy_slots = 3\n",
    )
    .unwrap();
    assert_eq!(limite_maquina(maquina.path()), 3);
}

/// TESTS-SIN-CASA-REAL: under the suite the machine registry dir, and with
/// it the heavy slot dir, is a scratch dir, never the real
/// `~/.agent-relay`: a gate phase run in-process by a test must not take
/// or wait on the machine slot the real gates hold.
#[test]
fn the_suite_never_resolves_the_real_machine_dir() {
    if std::env::var_os("NEXTEST_RUN_ID").is_none() {
        return;
    }
    let maquina = relay_core::entorno::agent_relay_dir().expect("machine dir");
    let real = relay_core::entorno::casa().map(|h| h.join(".agent-relay"));
    assert_ne!(Some(maquina.clone()), real, "suite on the real machine dir");
    assert_ne!(
        Some(relay_gate::ranuras::dir_ranuras(&maquina)),
        real.map(|r| r.join("slots")),
    );
}
