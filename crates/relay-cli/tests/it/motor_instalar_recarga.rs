//! `relay motor instalar` reloads and never lies, and `--help` never runs.
//!
//! The macOS tests drive the real binary against a `launchctl` double
//! (testkit `write_double`), never the real one: a service already loaded
//! is unloaded before the new plist is loaded; a load that does not leave
//! the label loaded (or fails outright) exits non-zero without printing
//! `installed`. The Linux mirror drives a `systemctl` double the same
//! way. Help asks never reach either double nor write the service file.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Hermetic run of the built binary: blank temp HOME, the double's dir
/// first on `PATH`, registry inside the temp dir, no inherited session.
fn relay_en(home: &Path, bin_dir: &Path) -> Command {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.env_clear();
    cmd.current_dir(home);
    cmd.env("HOME", home);
    cmd.env("PATH", relay_core::testkit::bin::path_prepending(bin_dir));
    cmd.env("AGENT_RELAY_DIR", home.join(".agent-relay"));
    cmd.env("AGENT_RELAY_SKILL", home.join("skill-inexistente"));
    cmd.env_remove("AGENT_RELAY_SESION");
    cmd
}

fn correr(cmd: &mut Command) -> (i32, String, String) {
    let out = cmd.output().expect("el binario relay corre");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Relative paths under `dir`, sorted: the HOME snapshot the tour pins.
fn arbol(dir: &Path) -> Vec<PathBuf> {
    fn visita(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for entrada in std::fs::read_dir(dir).expect("read_dir") {
            let ruta = entrada.expect("entry").path();
            out.push(ruta.strip_prefix(base).expect("bajo base").to_path_buf());
            if ruta.is_dir() {
                visita(base, &ruta, out);
            }
        }
    }
    let mut out = Vec::new();
    if dir.is_dir() {
        visita(dir, dir, &mut out);
    }
    out.sort();
    out
}

/// `launchctl` double: logs every call, keeps the loaded state in a file,
/// registers the label on `load` only when the `registra` marker exists,
/// and fails `load` when the `fail-load` marker exists.
#[cfg(target_os = "macos")]
fn doble_launchctl(bin: &Path, estado_dir: &Path) -> PathBuf {
    let estado = estado_dir.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        bin,
        "launchctl",
        &format!(
            "#!/bin/sh\n\
             echo \"$@\" >> \"{estado}/calls.log\"\n\
             case \"$1\" in\n\
             list) [ -f \"{estado}/loaded\" ] && exit 0 || exit 1 ;;\n\
             unload) rm -f \"{estado}/loaded\"; exit 0 ;;\n\
             load)\n\
               if [ -f \"{estado}/fail-load\" ]; then echo \"Load failed: 5: Input/output error\" >&2; exit 5; fi\n\
               if [ -f \"{estado}/registra\" ]; then touch \"{estado}/loaded\"; fi\n\
               exit 0 ;;\n\
             esac\n\
             exit 0\n"
        ),
        "@echo off\r\nexit 0\r\n",
    )
}

/// Orden de la primera aparición de cada verbo en el log del doble.
#[cfg(target_os = "macos")]
fn orden_de_verbos(log: &str, verbos: &[&str]) -> Vec<usize> {
    verbos
        .iter()
        .map(|v| {
            log.lines()
                .position(|l| l.split_whitespace().next() == Some(*v))
                .unwrap_or_else(|| panic!("sin llamada {v} en:\n{log}"))
        })
        .collect()
}

/// Ya cargado: descarga (y espera) antes de cargar el plist nuevo, y la
/// salida dice `installed` solo con la etiqueta cargada.
#[test]
#[cfg(target_os = "macos")]
fn instalar_descarga_antes_de_cargar_si_ya_estaba_cargado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(estado.join("loaded"), "").expect("loaded");
    std::fs::write(estado.join("registra"), "").expect("registra");
    doble_launchctl(&bin, &estado);

    let mut cmd = relay_en(&home, &bin);
    cmd.args(["motor", "instalar"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);

    assert_eq!(codigo, 0, "{stdout}{stderr}");
    assert!(
        stdout.contains("installed cl.jitdata.relay.motor"),
        "{stdout}"
    );
    let plist = home.join("Library/LaunchAgents/cl.jitdata.relay.motor.plist");
    assert!(plist.is_file(), "plist escrito: {}", plist.display());
    let log = std::fs::read_to_string(estado.join("calls.log")).expect("calls.log");
    let orden = orden_de_verbos(&log, &["list", "unload", "load"]);
    assert!(
        orden[0] < orden[1] && orden[1] < orden[2],
        "descarga antes de cargar:\n{log}"
    );
}

/// `launchctl load` con salida 0 que no deja la etiqueta cargada: el
/// comando sale distinto de 0 con el error y no imprime `installed`.
#[test]
#[cfg(target_os = "macos")]
fn carga_que_no_registra_la_etiqueta_falla_sin_installed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    // Sin `loaded` ni `registra`: load sale 0 pero no carga nada.
    doble_launchctl(&bin, &estado);

    let mut cmd = relay_en(&home, &bin);
    cmd.args(["motor", "instalar"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);

    assert_ne!(codigo, 0, "{stdout}{stderr}");
    assert!(!stdout.contains("installed"), "{stdout}");
    assert!(stderr.contains("cl.jitdata.relay.motor"), "{stderr}");
}

/// `launchctl load` que falla con error: salida distinta de 0, sin
/// `installed`.
#[test]
#[cfg(target_os = "macos")]
fn carga_con_error_de_launchctl_falla_sin_installed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(estado.join("fail-load"), "").expect("fail-load");
    doble_launchctl(&bin, &estado);

    let mut cmd = relay_en(&home, &bin);
    cmd.args(["motor", "instalar"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);

    assert_ne!(codigo, 0, "{stdout}{stderr}");
    assert!(!stdout.contains("installed"), "{stdout}");
}

/// `systemctl` double (Linux): logs every call; `is-active` succeeds only
/// with the `active` marker, which `restart`/`start` create and which a
/// `fail-restart` marker turns into a restart failure.
#[cfg(target_os = "linux")]
fn doble_systemctl(bin: &Path, estado_dir: &Path) -> PathBuf {
    let estado = estado_dir.to_string_lossy().into_owned();
    relay_core::testkit::bin::write_double(
        bin,
        "systemctl",
        &format!(
            "#!/bin/sh\n\
             echo \"$@\" >> \"{estado}/calls.log\"\n\
             case \"$*\" in\n\
             *daemon-reload*) exit 0 ;;\n\
             *enable*) exit 0 ;;\n\
             *restart*)\n\
               if [ -f \"{estado}/fail-restart\" ]; then echo \"restart failed\" >&2; exit 1; fi\n\
               touch \"{estado}/active\"; exit 0 ;;\n\
             *is-active*) [ -f \"{estado}/active\" ] && exit 0 || exit 3 ;;\n\
             esac\n\
             exit 0\n"
        ),
        "@echo off\r\nexit 0\r\n",
    )
}

/// Ya activo: `restart` (no solo start) deja corriendo la unit nueva, y
/// la verificación `is-active` cierra la instalación.
#[test]
#[cfg(target_os = "linux")]
fn instalar_reinicia_la_unit_ya_activa_y_verifica() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(estado.join("active"), "").expect("active");
    doble_systemctl(&bin, &estado);

    let mut cmd = relay_en(&home, &bin);
    cmd.args(["motor", "instalar"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);

    assert_eq!(codigo, 0, "{stdout}{stderr}");
    assert!(
        stdout.contains("installed cl.jitdata.relay.motor"),
        "{stdout}"
    );
    let unit = home.join(".config/systemd/user/relay-motor.service");
    assert!(unit.is_file(), "unit escrita: {}", unit.display());
    let log = std::fs::read_to_string(estado.join("calls.log")).expect("calls.log");
    assert!(log.contains("restart"), "con restart:\n{log}");
    assert!(log.contains("is-active"), "con verificación:\n{log}");
}

/// Un `restart` que falla sale distinto de 0 y no imprime `installed`.
#[test]
#[cfg(target_os = "linux")]
fn reinicio_fallido_falla_sin_installed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(estado.join("fail-restart"), "").expect("fail-restart");
    doble_systemctl(&bin, &estado);

    let mut cmd = relay_en(&home, &bin);
    cmd.args(["motor", "instalar"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);

    assert_ne!(codigo, 0, "{stdout}{stderr}");
    assert!(!stdout.contains("installed"), "{stdout}");
}

/// `motor instalar --help`/`-h`: ayuda y salida 0 sin llamar a
/// `launchctl` ni escribir el plist.
#[test]
fn motor_instalar_help_no_llama_a_launchctl_ni_escribe_el_plist() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    #[cfg(target_os = "macos")]
    doble_launchctl(&bin, &estado);

    for flag in ["--help", "-h"] {
        let mut cmd = relay_en(&home, &bin);
        cmd.args(["motor", "instalar", flag]);
        let (codigo, stdout, stderr) = correr(&mut cmd);
        assert_eq!(codigo, 0, "{flag} {stdout}{stderr}");
        assert!(stdout.contains("uso: relay motor"), "{flag} {stdout}");
    }
    #[cfg(target_os = "macos")]
    assert!(
        !estado.join("calls.log").exists(),
        "la ayuda no llamó a launchctl"
    );
    assert!(
        !home
            .join("Library/LaunchAgents/cl.jitdata.relay.motor.plist")
            .exists(),
        "la ayuda no escribió el plist"
    );
    assert!(
        !home
            .join(".config/systemd/user/relay-motor.service")
            .exists(),
        "la ayuda no escribió la unit"
    );
}

/// `--retirar-fondo` es booleano: `--help`/`-h` tras él sigue siendo ayuda
/// (nunca se ejecuta la instalación): sin llamar a `launchctl` ni escribir
/// el plist o la unit.
#[test]
fn motor_instalar_retirar_fondo_help_no_instala() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    let estado = tmp.path().join("estado");
    for dir in [&home, &bin, &estado] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    #[cfg(target_os = "macos")]
    doble_launchctl(&bin, &estado);

    for flag in ["--help", "-h"] {
        let mut cmd = relay_en(&home, &bin);
        cmd.args(["motor", "instalar", "--retirar-fondo", flag]);
        let (codigo, stdout, stderr) = correr(&mut cmd);
        assert_eq!(codigo, 0, "{flag} {stdout}{stderr}");
        assert!(stdout.contains("uso: relay motor"), "{flag} {stdout}");
        assert!(!stdout.contains("installed"), "{flag} {stdout}");
    }
    #[cfg(target_os = "macos")]
    assert!(
        !estado.join("calls.log").exists(),
        "la ayuda no llamó a launchctl"
    );
    assert!(
        !home
            .join("Library/LaunchAgents/cl.jitdata.relay.motor.plist")
            .exists(),
        "la ayuda no escribió el plist"
    );
    assert!(
        !home
            .join(".config/systemd/user/relay-motor.service")
            .exists(),
        "la ayuda no escribió la unit"
    );
}

/// Lo que va después de `--` es del programa envuelto: su `--help` no es
/// el nuestro y el programa corre.
#[test]
#[cfg(unix)]
fn lo_que_sigue_a_la_doble_barra_lo_corre_el_programa_envuelto() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    for dir in [&home, &bin] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let mut cmd = relay_en(&home, &bin);
    cmd.args(["recursos", "slot", "burn", "--", "/bin/echo", "--help"]);
    let (codigo, stdout, stderr) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{stdout}{stderr}");
    assert!(stdout.contains("--help"), "{stdout}");
}

/// Recorrido: cada comando con `--help` sale 0 y no crea ni cambia
/// archivos en un HOME temporal. El registro va fuera del HOME (`relay!()`
/// lo fija en su temp dir), así que el árbol debe quedar vacío.
#[test]
fn recorrido_help_no_crea_ni_cambia_archivos_en_el_home() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).expect("mkdir");
    let antes = arbol(&home);

    let mut recorridos: Vec<Vec<&str>> = [
        "archivar",
        "away",
        "build",
        "check_report",
        "costo_fondo",
        "despertar",
        "despliegue",
        "dev_worktree",
        "estado",
        "focus",
        "fusionar-registro",
        "gate_cola",
        "generar",
        "inbox",
        "install",
        "lanzar",
        "medir",
        "motor",
        "panel",
        "pendientes",
        "publicar",
        "quien",
        "skill_al_dia",
        "stale_worktrees",
        "status",
        "trinquete",
        "update",
        "verificar",
        "wake",
    ]
    .iter()
    .map(|c| vec![*c, "--help"])
    .collect();
    recorridos.push(vec!["motor", "instalar", "--help"]);
    recorridos.push(vec!["motor", "-h"]);

    for args in &recorridos {
        let mut cmd = relay_core::testkit::bin::relay!();
        cmd.args(args);
        cmd.current_dir(&home);
        cmd.env("HOME", &home);
        let (codigo, stdout, stderr) = correr(&mut cmd);
        assert_eq!(codigo, 0, "{args:?} {stdout}{stderr}");
        assert!(
            !stdout.is_empty() || !stderr.is_empty(),
            "{args:?} sin ayuda"
        );
    }
    assert_eq!(arbol(&home), antes, "el HOME cambió con --help");
    assert!(antes.is_empty());
}
