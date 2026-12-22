//! MOTOR-UNICO: one motor per casa, and `--help` starts nothing.
//!
//! The 2026-12-15 double motor (`motor --help` ran a second motor for
//! 5.5 h) is locked out end to end through the built binary: help prints
//! usage on stdout with exit 0 and no lock; a second `run` on a live casa
//! exits non-zero without one pass and names the live pid; once the first
//! motor dies the casa starts normally; `tick` respects the same lock.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

/// Upper bound for each wait. A pass that passes takes 5–27 s on the gate
/// machine; under load (~30) the first pass alone went past the old 30 s
/// and the test failed on PRs that do not touch the motor (#1942, #1995,
/// KERNEL-PASADA-ACOTADA). A bound, not a target: a healthy run returns as
/// soon as the condition holds.
const TOPE_ESPERA: Duration = Duration::from_secs(120);

/// Hermetic env, like the baseline's: a blank HOME with no skill, no
/// session, far from any checkout. AGENT_RELAY_DIR is cleared so only the
/// explicit `--casa` selects the casa.
fn entorno(tmp: &Path) -> Vec<(String, String)> {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    vec![
        ("PATH".to_string(), path),
        ("HOME".to_string(), tmp.to_string_lossy().into_owned()),
        // The pass sweeps the system temp roots for orphan build
        // dirs (a full process snapshot per candidate): with the
        // env cleared those roots are the runner's own temp, and
        // the sweep alone outlives the wait below. Pin them here,
        // like HOME, so the pass only ever scans this test's tmp.
        ("TEMP".to_string(), tmp.to_string_lossy().into_owned()),
        ("TMP".to_string(), tmp.to_string_lossy().into_owned()),
        ("TMPDIR".to_string(), tmp.to_string_lossy().into_owned()),
        (
            "AGENT_RELAY_SKILL".to_string(),
            tmp.join("skill").to_string_lossy().into_owned(),
        ),
        ("RELAY_REPO".to_string(), "/inexistente".to_string()),
    ]
}

fn spawn(nombre: &str, args: &[&str], tmp: &Path, casa: &Path) -> Child {
    let casa_s = casa.to_string_lossy().into_owned();
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg(nombre);
    cmd.args(args);
    cmd.args(["--casa", casa_s.as_str()]);
    cmd.current_dir(tmp);
    cmd.env_clear();
    for (k, v) in entorno(tmp) {
        cmd.env(k, v);
    }
    cmd.env_remove("AGENT_RELAY_DIR");
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.spawn().expect("el binario relay corre")
}

/// Waits up to `tope` for `cond` on the casa; panics with `que` on timeout.
fn esperar<F>(casa: &Path, tope: Duration, que: &str, mut cond: F)
where
    F: FnMut() -> bool,
{
    let inicio = Instant::now();
    while !cond() {
        if inicio.elapsed() > tope {
            panic!("timeout esperando {que} en {}", casa.display());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Seeds the macOS sleep-source cache (`reposo`) with the machine's
/// current waketime, so the first pass takes the `sysctl` fast path
/// instead of parsing a fresh `pmset -g log` — seconds under load,
/// and the only real wait before the first pass lands in
/// `motor.log`. Empty intervals suffice: this casa has no projects
/// or leases for a deadline discount to read. A wake between the
/// seeding and the motor's own `sysctl` only reopens the slow path
/// (the pass still lands, just later): a bound, not a bet.
#[cfg(target_os = "macos")]
fn seed_sleep_cache(casa: &Path) {
    let salida = std::process::Command::new("sysctl")
        .args(["-n", "kern.waketime"])
        .output();
    let Some(salida) = salida.ok().filter(|s| s.status.success()) else {
        return;
    };
    let Some(wake) = relay_core::tiempo::waketime_de(&String::from_utf8_lossy(&salida.stdout))
    else {
        return;
    };
    let _ = relay_log::estado::guardar(
        casa,
        relay_engine_servicio::reposo_macos::CLAVE_CACHE,
        &relay_engine_servicio::reposo_macos::valor_cache(&wake, &[]),
    );
}

#[cfg(not(target_os = "macos"))]
fn seed_sleep_cache(_casa: &Path) {}

fn pid_del_candado(casa: &Path) -> Option<String> {
    // The pid lives beside the lock: Windows locks are mandatory, so the
    // locked file itself cannot be read by the contender.
    std::fs::read_to_string(casa.join("motor.pid"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Runs to completion, killing the child past `tope`.
fn salir_con_tope(mut hijo: Child, tope: Duration, que: &str) -> (i32, String, String) {
    let inicio = Instant::now();
    loop {
        if let Some(estado) = hijo.try_wait().expect("try_wait") {
            let salida = hijo.wait_with_output().expect("salida");
            return (
                estado.code().unwrap_or(-1),
                String::from_utf8_lossy(&salida.stdout).into_owned(),
                String::from_utf8_lossy(&salida.stderr).into_owned(),
            );
        }
        if inicio.elapsed() > tope {
            let _ = hijo.kill();
            panic!("timeout esperando {que}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn matar(mut hijo: Child, que: &str) {
    let _ = hijo.kill();
    esperar_muerte(&mut hijo, que);
}

fn esperar_muerte(hijo: &mut Child, que: &str) {
    let inicio = Instant::now();
    while hijo.try_wait().expect("try_wait").is_none() {
        if inicio.elapsed() > Duration::from_secs(15) {
            let _ = hijo.kill();
            panic!("timeout matando {que}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `--help` prints usage on stdout, exits 0, and takes no lock.
#[test]
fn help_prints_usage_on_stdout_without_lock() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let casa = tmp.path().join("casa");
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("motor");
    cmd.arg("--help");
    cmd.current_dir(tmp.path());
    cmd.env_clear();
    for (k, v) in entorno(tmp.path()) {
        cmd.env(k, v);
    }
    cmd.env_remove("AGENT_RELAY_DIR");
    let salida = cmd.output().expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&salida.stdout);
    assert!(stdout.contains("uso: relay motor"), "sin uso: {stdout}");
    assert!(
        !tmp.path().join(".agent-relay").join("motor.lock").exists(),
        "help must not take the lock"
    );
    assert!(!casa.join("motor.lock").exists());
}

/// A second `run` on a live casa exits non-zero without one pass and names
/// the live pid; once the first motor dies the casa starts normally; a
/// `tick` while the motor lives does not run.
#[test]
fn second_run_on_live_casa_exits_without_a_pass() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let casa = tmp.path().join("casa");
    seed_sleep_cache(&casa);

    let primero = spawn("motor", &["run", "--cada", "3600"], tmp.path(), &casa);
    let pid_primero = primero.id().to_string();
    esperar(&casa, TOPE_ESPERA, "candado del primer motor", || {
        pid_del_candado(&casa).as_deref() == Some(pid_primero.as_str())
    });
    // The first pass appends one line; `--cada 3600` keeps this motor to
    // that single line for the rest of the test.
    esperar(&casa, TOPE_ESPERA, "primera pasada", || {
        casa.join("motor.log").is_file()
    });
    let log_antes = std::fs::read(casa.join("motor.log")).expect("motor.log");

    let segundo = spawn("motor", &["run", "--cada", "3600"], tmp.path(), &casa);
    let (codigo, stdout, stderr) = salir_con_tope(segundo, TOPE_ESPERA, "segundo run");
    assert_ne!(
        codigo, 0,
        "second run must exit non-zero: {stdout} {stderr}"
    );
    assert!(
        stderr.contains(&pid_primero),
        "names the live pid: {stderr}"
    );
    // No settling sleep: the second run already exited, and its lock
    // refusal precedes any pass; the live motor's next pass is
    // `--cada 3600` away, so nothing can append to the log from here.
    let log_despues = std::fs::read(casa.join("motor.log")).expect("motor.log");
    assert_eq!(
        log_antes, log_despues,
        "the second run took no pass of its own"
    );
    assert!(!stdout.contains("tick:"), "{stdout}");

    let tick = spawn("motor", &["tick"], tmp.path(), &casa);
    let (codigo, stdout, stderr) = salir_con_tope(tick, TOPE_ESPERA, "tick con motor vivo");
    assert_ne!(
        codigo, 0,
        "tick must not run with a live motor: {stdout} {stderr}"
    );
    assert!(!stdout.contains("tick:"), "{stdout}");

    matar(primero, "primer motor");
    let tercero = spawn("motor", &["run", "--cada", "3600"], tmp.path(), &casa);
    let pid_tercero = tercero.id().to_string();
    esperar(&casa, TOPE_ESPERA, "candado del tercer motor", || {
        pid_del_candado(&casa).as_deref() == Some(pid_tercero.as_str())
    });
    matar(tercero, "tercer motor");
}
