//! RESOURCES-SLOTS criteria 1 and 3 over the slot locks.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::ranuras::{es_pesado, limite_maquina, take_slot};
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
    let home = tempfile::tempdir().unwrap();
    assert!(limite_maquina(home.path()) >= 1);
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[topes]\ngate_concurrencia = 1\n\n[resources]\nheavy_slots = 3\n",
    )
    .unwrap();
    assert_eq!(limite_maquina(home.path()), 3);
}
