//! RUST-51 criteria over the fake clock: adoption without duplicates (1)
//! and quota freed within a second of a child finishing (2).
//!
//! No real `sleep`, no real pids: every child is a `FalsoProceso` driven by
//! an explicit now, and the pid directory lives in a tempdir.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;

use relay_core::testkit::FalsoProceso;
use relay_engine::adoptar::{filtrar, leer_candidatos};
use relay_engine::cupo::{puede_lanzar, Cupo, Recursos};
use relay_engine::supervisor::Supervisor;

fn dir_pids(nombres: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    for (nombre, pid) in nombres {
        std::fs::write(dir.path().join(nombre), pid).expect("pid");
    }
    dir
}

/// Criterion 1: killing the engine and restarting adopts the live sessions
/// and launches no duplicates.
#[test]
fn reinicio_adopta_vivas_sin_duplicar() {
    let dir = dir_pids(&[
        ("a.pid", "111"),
        ("b.pid", "222"),
        ("viejo.pid", "999"),
        ("roto.pid", "no-un-pid"),
    ]);
    std::fs::write(dir.path().join("notas.txt"), "no es un pid").expect("notas");
    let viva = |pid: u32| pid == 111;

    let candidatos = leer_candidatos(dir.path()).expect("candidatos");
    assert_eq!(
        candidatos.len(),
        3,
        "solo los .pid con pid entran: {candidatos:?}"
    );

    // First boot adopts the only live session.
    let mut motor = Supervisor::<FalsoProceso>::nuevo(4);
    let adoptadas = filtrar(&candidatos, &viva, &motor.sesiones());
    assert_eq!(adoptadas, vec!["a".to_string()]);
    for sesion in &adoptadas {
        motor
            .adoptar(sesion, FalsoProceso::nuevo(111), "p1")
            .expect("adopta");
    }
    assert_eq!(motor.vivos(), 1);
    assert_eq!(motor.lanzamientos(), 0, "adoptar no lanza");

    // Restart: the same directory adopts nothing new and launches nothing.
    let mut de_nuevo = Supervisor::<FalsoProceso>::nuevo(4);
    let otra_vez = filtrar(&candidatos, &viva, &motor.sesiones());
    assert!(otra_vez.is_empty(), "sin duplicados: {otra_vez:?}");
    for sesion in filtrar(&candidatos, &viva, &de_nuevo.sesiones()) {
        de_nuevo
            .adoptar(&sesion, FalsoProceso::nuevo(111), "p1")
            .expect("adopta");
    }
    assert_eq!(de_nuevo.vivos(), 1);
    assert_eq!(de_nuevo.lanzamientos(), 0);
}

/// Criterion 2: a finished child frees its quota in less than 1 s.
///
/// A fake `sleep` ending at T=100 reaps at T=100.5: the slot is free half a
/// simulated second after the exit, with no real waiting.
#[test]
fn hijo_terminado_libera_cupo_en_menos_de_un_segundo() {
    let fin = 100.0;
    let mut motor = Supervisor::<FalsoProceso>::nuevo(1);
    motor
        .registrar("s1", FalsoProceso::dormido(7, fin), "p1")
        .expect("reserva");
    assert_eq!(motor.vivos(), 1);

    // Half a simulated second after the exit the reap frees the slot.
    let cosecha = fin + 0.5;
    motor.avanzar(cosecha);
    let libres = motor.cosechar();
    assert_eq!(libres, vec!["s1".to_string()]);
    assert!(
        cosecha - fin < 1.0,
        "el cupo se libera antes de 1 s del fin ({} s)",
        cosecha - fin
    );

    // The freed slot takes a new session at once.
    motor
        .registrar("s2", FalsoProceso::nuevo(8), "p1")
        .expect("el cupo liberado acepta");
    assert_eq!(motor.vivos(), 1);
}

/// Stopping a session kills it and frees its slot; unknown sessions are false.
#[test]
fn detener_mata_y_libera() {
    let mut motor = Supervisor::<FalsoProceso>::nuevo(2);
    motor
        .registrar("s1", FalsoProceso::nuevo(11), "p1")
        .expect("reserva");
    assert!(motor.detener("s1"));
    assert!(!motor.detener("s1"), "dos veces es falso");
    assert_eq!(motor.vivos(), 0);
    motor
        .registrar("s2", FalsoProceso::nuevo(12), "p1")
        .expect("el cupo vuelve");
}

/// The machine cap denies over the top, like `core/records.py`.
#[test]
fn cupo_lleno_rechaza() {
    let mut cupo = Cupo::nuevo(1);
    cupo.reservar("s1", "p1").expect("cabe");
    assert!(cupo.reservar("s2", "p1").is_err(), "lleno rechaza");
    assert!(cupo.liberar("s1"));
    cupo.reservar("s2", "p1").expect("liberado acepta");
    assert_eq!(cupo.vivos_de("p1"), 1);
}

/// Fair share: below the share it launches; over it with a waiting project
/// it yields; over it with no demand it still launches.
#[test]
fn parte_justa_por_proyecto() {
    let sanos = Recursos::default();
    let tope = 4;
    let conteo = HashMap::from([("a".to_string(), 1), ("b".to_string(), 0)]);
    let (puede, razon) = puede_lanzar(tope, &conteo, "a", &|_| false, &sanos, 20.0);
    assert!(puede, "bajo la parte lanza: {razon:?}");

    let lleno = HashMap::from([("a".to_string(), 2), ("b".to_string(), 2)]);
    let (puede, razon) = puede_lanzar(tope, &lleno, "a", &|_| true, &sanos, 20.0);
    assert!(!puede, "la máquina llena no lanza");
    assert!(razon.unwrap_or_default().contains("sin cupo"));

    let desigual = HashMap::from([("a".to_string(), 2), ("b".to_string(), 0)]);
    let (puede, razon) = puede_lanzar(tope, &desigual, "a", &|o| o == "b", &sanos, 20.0);
    assert!(!puede, "sobre la parte con demanda espera");
    assert!(razon.unwrap_or_default().contains("parte justa"));

    let (puede, _) = puede_lanzar(tope, &desigual, "a", &|_| false, &sanos, 20.0);
    assert!(puede, "sobre la parte sin demanda lanza");
}

/// GUARDA-RECURSOS: low disk refuses before the quota, naming both amounts.
#[test]
fn recursos_disco_bajo_rechaza() {
    use relay_engine::cupo::Recursos;
    let conteo = HashMap::from([("a".to_string(), 0)]);
    let bajos = Recursos {
        disco_libre_gb: 12.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &bajos, 20.0);
    assert!(!puede, "no disk means no launch");
    assert_eq!(razon.as_deref(), Some("free disk 12 GB < 20 GB"));
}

/// GUARDA-RECURSOS: low memory refuses even with disk and quota to spare.
#[test]
fn recursos_memoria_baja_rechaza() {
    use relay_engine::cupo::Recursos;
    let conteo = HashMap::from([("a".to_string(), 0)]);
    let corta = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: true,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &corta, 20.0);
    assert!(!puede, "no memory means no launch");
    assert!(
        razon.unwrap_or_default().contains("low memory"),
        "the reason names the memory"
    );
}

/// GUARDA-RECURSOS: with disk and memory fine the quota decides as before.
#[test]
fn recursos_sanos_mantienen_el_cupo() {
    use relay_engine::cupo::Recursos;
    let conteo = HashMap::from([("a".to_string(), 1), ("b".to_string(), 0)]);
    let sanos = Recursos {
        disco_libre_gb: 100.0,
        memoria_baja: false,
    };
    let (puede, razon) = puede_lanzar(4, &conteo, "a", &|_| false, &sanos, 20.0);
    assert!(puede, "healthy resources launch: {razon:?}");
}
