//! RESOURCES-SLOTS criteria 1 and 3 over the slot locks.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::ranuras::{es_pesado, limite_maquina, take_slot, take_slot_como, take_slot_skill};
use std::time::{Duration, Instant};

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

// SKILL-INSTALA-SIN-COLA: with one slot held, a waiting skill install takes
// the freed slot before a waiting dev, and the dev still announces its wait.
#[test]
fn a_waiting_skill_takes_the_freed_slot_before_a_waiting_dev() {
    use std::sync::{Arc, Barrier, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let primera = take_slot(dir.path(), 1, Duration::from_millis(10), &mut |_| {}).unwrap();
    let ruta = dir.path().to_path_buf();
    let listos = Arc::new(Barrier::new(3));
    let orden: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let esperar_dev =
        |listos: Arc<Barrier>, orden: Arc<Mutex<Vec<&'static str>>>, ruta: std::path::PathBuf| {
            std::thread::spawn(move || {
                listos.wait();
                let mut espero = false;
                let r = take_slot_como(&ruta, 1, false, Duration::from_millis(10), &mut |_| {
                    espero = true;
                })
                .unwrap();
                orden.lock().unwrap().push("dev");
                assert!(espero, "dev must announce its wait");
                drop(r);
            })
        };
    let dev = esperar_dev(Arc::clone(&listos), Arc::clone(&orden), ruta.clone());
    let listos_skill = Arc::clone(&listos);
    let orden_skill = Arc::clone(&orden);
    let ruta_skill = ruta.clone();
    let skill = std::thread::spawn(move || {
        listos_skill.wait();
        let mut espero = false;
        let r = take_slot_skill(&ruta_skill, 1, Duration::from_millis(10), &mut |_| {
            espero = true;
        })
        .unwrap();
        orden_skill.lock().unwrap().push("skill");
        assert!(espero, "skill must announce its wait");
        drop(r);
    });
    listos.wait();
    // Both waiters run before the holder frees the slot: the skill's marker
    // is on disk, so the dev yields the freed slot to it.
    let limite = Instant::now() + Duration::from_secs(10);
    let hay_marca = || {
        dir.path()
            .read_dir()
            .map(|d| {
                d.flatten().any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(".espera-skill-")
                })
            })
            .unwrap_or(false)
    };
    while !hay_marca() {
        assert!(
            Instant::now() < limite,
            "the skill never announced its wait"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    drop(primera);
    dev.join().unwrap();
    skill.join().unwrap();
    assert_eq!(
        orden.lock().unwrap().as_slice(),
        ["skill", "dev"],
        "the freed slot goes to the skill first"
    );
}

// SKILL-INSTALA-SIN-COLA: a dev never takes the last free slot while a live
// skill marker is announced — it keeps announcing its wait instead.
#[test]
fn a_dev_yields_while_a_live_skill_marker_is_announced() {
    let dir = tempfile::tempdir().unwrap();
    let marca = dir
        .path()
        .join(format!(".espera-skill-{}-0", std::process::id()));
    std::fs::write(&marca, "").unwrap();
    let ruta = dir.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let hilo = std::thread::spawn(move || {
        let mut espero = false;
        let r = take_slot_como(&ruta, 1, false, Duration::from_millis(10), &mut |_| {
            espero = true;
        })
        .unwrap();
        assert!(espero, "the dev must announce its wait");
        tx.send(()).unwrap();
        drop(r);
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "the dev took the free slot while a skill install waited"
    );
    std::fs::remove_file(&marca).unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the dev takes the slot once the skill marker is gone");
    hilo.join().unwrap();
}

// SKILL-INSTALA-SIN-COLA: a stale skill marker of a dead waiter never blocks
// a dev.
#[test]
fn a_stale_skill_marker_never_blocks_a_dev() {
    let dir = tempfile::tempdir().unwrap();
    // A surely-dead pid: the marker names a waiter nothing holds.
    let pid: i32 = 2_000_000_000;
    assert!(
        !relay_core::proceso::viva(pid),
        "the stale-marker pid must be dead"
    );
    std::fs::write(dir.path().join(format!(".espera-skill-{pid}-0")), "").unwrap();
    let mut espero = false;
    let r = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
        espero = true;
    })
    .unwrap();
    assert!(
        !espero,
        "no live skill waits, the dev takes the slot at once"
    );
    assert_eq!(r.indice, 0);
    assert!(
        !dir.path().join(format!(".espera-skill-{pid}-0")).exists(),
        "the stale marker is swept"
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
