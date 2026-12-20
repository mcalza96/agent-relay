//! The consumer event (`consumidor::asegurar`) over a temporary root and the
//! shared fake spawner. Replaces the Python tests of `core.consumer.asegurar`.
//! Liveness and the owner's cut go through the single process owner, so the
//! lease pids below are real: the suite's own pid is always alive,
//! `i32::MAX` is never alive, and only unix spawns a killable sleeper.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::FalsoCriador;
use relay_engine_base::consumidor::{asegurar, ruta, Evento, Resultado};
use std::path::Path;

fn evento<'a>(raiz: &'a Path, argv: &'a [String]) -> Evento<'a> {
    Evento {
        nombre: "gate-drenador",
        raiz,
        argv,
        log: None,
        candado: None,
    }
}

fn log(raiz: &Path) -> String {
    std::fs::read_to_string(ruta(raiz, "gate-drenador", "log")).unwrap_or_default()
}

fn propio() -> i32 {
    i32::try_from(std::process::id()).unwrap_or(1)
}

#[test]
fn without_a_lease_it_launches_and_bumps_the_generation() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 0.0, &mut criador),
        Resultado::Lanza(1)
    );
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 0.0, &mut criador),
        Resultado::Lanza(2)
    );
    assert_eq!(criador.lanzados, 2);
    assert!(log(d.path()).contains("lanza g=2"));
}

#[test]
fn a_live_lease_in_force_is_busy_and_launches_nothing() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(
        &plazo,
        format!("{{\"pid\": {}, \"inicio\": 0, \"fin\": 500}}", propio()),
    )
    .unwrap();
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 100.0, &mut criador),
        Resultado::Ocupado(1)
    );
    assert_eq!(criador.lanzados, 0);
    assert!(log(d.path()).contains("ocupado g=1"));
}

#[test]
fn an_expired_own_lease_is_relieved_without_a_kill() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(
        &plazo,
        format!("{{\"pid\": {}, \"inicio\": 0, \"fin\": 50}}", propio()),
    )
    .unwrap();
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 100.0, &mut criador),
        Resultado::Relevo(1, "plazo vencido")
    );
    assert!(relay_core::proceso::viva(propio()), "no suicide");
    assert_eq!(criador.lanzados, 1);
    assert!(log(d.path()).contains("relevo g=1 (plazo vencido)"));
}

#[test]
fn a_dead_owner_is_relieved_without_a_kill() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(&plazo, r#"{"pid": 2147483647, "inicio": 0, "fin": 500}"#).unwrap();
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 100.0, &mut criador),
        Resultado::Relevo(1, "dueño muerto")
    );
    assert_eq!(criador.lanzados, 1);
    assert!(log(d.path()).contains("relevo g=1 (dueño muerto)"));
}

/// The cut itself, over a real sleeper the event must end: `senal_suave`
/// (the portable owner) instead of the old `kill -TERM` command.
#[test]
#[cfg(unix)]
fn an_expired_live_owner_is_killed_and_relieved() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let mut hijo = std::process::Command::new("/bin/sleep")
        .arg("60")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn sleeper");
    let pid = i32::try_from(hijo.id()).expect("child pid fits i32");
    assert!(relay_core::proceso::viva(pid), "sleeper starts alive");
    let plazo = ruta(d.path(), "gate-drenador", "plazo");
    std::fs::write(
        &plazo,
        format!("{{\"pid\": {pid}, \"inicio\": 0, \"fin\": 50}}"),
    )
    .unwrap();
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(d.path(), &argv), 100.0, &mut criador),
        Resultado::Relevo(1, "plazo vencido")
    );
    let tope = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        // Reap the zombie: `viva` counts unreaped children as alive.
        let _ = hijo.try_wait();
        if !relay_core::proceso::viva(pid) {
            break;
        }
        assert!(
            std::time::Instant::now() < tope,
            "sleeper {pid} still alive 5s after the cut"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(criador.lanzados, 1);
    assert!(log(d.path()).contains("relevo g=1 (plazo vencido)"));
    let _ = hijo.wait();
}

#[test]
fn code_from_a_dev_worktree_is_refused() {
    if std::env::var("SCRUM_TEST_REPO").is_ok() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let raiz = d.path().join("ses");
    let wt = d.path().join("wt");
    let gd = d.path().join("gitdir");
    std::fs::create_dir_all(&raiz).unwrap();
    std::fs::create_dir_all(wt.join("bin")).unwrap();
    std::fs::create_dir_all(&gd).unwrap();
    std::fs::write(gd.join("scrum-dev.json"), "{}").unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gd.display())).unwrap();
    std::fs::write(wt.join("bin/relay"), "").unwrap();
    let argv = vec![wt.join("bin/relay").to_string_lossy().into_owned()];
    let mut criador = FalsoCriador::nuevo(7);
    let r = asegurar(&evento(&raiz, &argv), 0.0, &mut criador);
    assert!(
        matches!(r, Resultado::Negado(ref t) if t.starts_with("negado: código de worktree de dev")),
        "{r:?}"
    );
    assert_eq!(criador.lanzados, 0);
}

#[test]
fn a_missing_root_is_invalid() {
    let argv = vec!["/bin/true".to_string()];
    let mut criador = FalsoCriador::nuevo(7);
    assert_eq!(
        asegurar(&evento(Path::new("/no/existe/x"), &argv), 0.0, &mut criador),
        Resultado::RaizInvalida
    );
}
