//! The home resolves without `HOME`: a launchd child must not build paths
//! relative to its working directory (M-7027: every launch blocked).
#![allow(clippy::expect_used)]

use relay_core::entorno::{casa, Entorno, Sistema};
use relay_core::testkit::IsolatedHome;
use std::path::{Path, PathBuf};

/// Serializes this file's tests: the toolchain test adjusts
/// `RUSTUP_HOME`/`CARGO_HOME` around guard creation, which the primitive's
/// own lock cannot cover (the adjustment precedes it).
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn home_resolves_from_the_account_when_home_is_unset_or_empty() {
    let _lock = env_lock();
    for valor in [None, Some("")] {
        let _isolated = IsolatedHome::with_home(valor.map(Path::new));
        let c = casa().expect("the account has a home");
        assert!(c.is_absolute(), "{}", c.display());
        let v = Sistema.var("HOME").expect("Sistema falls back too");
        assert!(Path::new(&v).is_absolute(), "{v}");
    }
}

/// TESTS-HOME-AISLADO-UNICO: while the guard lives a child process receives
/// the fake `HOME` and the real `RUSTUP_HOME`/`CARGO_HOME` (their defaults
/// under the real home when unset, so the rustup proxy never installs a
/// toolchain under the fake home); on drop the three variables return to
/// their captured values, including absence.
#[test]
fn isolated_home_pins_the_real_toolchain_dirs_and_restores_on_drop() {
    let _lock = env_lock();
    let real_home = std::env::var_os("HOME").expect("the suite runs with HOME");
    let real_rustup = std::env::var_os("RUSTUP_HOME");
    let real_cargo = std::env::var_os("CARGO_HOME");
    let home_path = PathBuf::from(&real_home);
    let pinned_rustup = real_rustup
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| home_path.join(".rustup").into_os_string());
    let pinned_cargo = real_cargo
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| home_path.join(".cargo").into_os_string());

    // Absence case: with no toolchain vars set, the child still receives
    // the real defaults, and the drop restores the absence.
    std::env::remove_var("RUSTUP_HOME");
    std::env::remove_var("CARGO_HOME");
    let guard = IsolatedHome::new();
    let fake_home = guard.path().expect("a tempdir home").to_path_buf();
    assert_eq!(
        std::env::var_os("HOME"),
        Some(fake_home.clone().into_os_string())
    );
    assert_eq!(std::env::var_os("RUSTUP_HOME"), Some(pinned_rustup.clone()));
    assert_eq!(std::env::var_os("CARGO_HOME"), Some(pinned_cargo.clone()));
    #[cfg(unix)]
    {
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg("printf '%s|%s|%s' \"$HOME\" \"$RUSTUP_HOME\" \"$CARGO_HOME\"")
            .output()
            .expect("the child runs");
        let text = String::from_utf8_lossy(&out.stdout);
        let parts: Vec<&str> = text.split('|').collect();
        assert_eq!(parts.len(), 3, "child output: {text}");
        assert_eq!(
            parts[0],
            fake_home.to_string_lossy(),
            "child sees the fake HOME"
        );
        assert_eq!(
            parts[1],
            PathBuf::from(&pinned_rustup).to_string_lossy(),
            "child sees the real RUSTUP_HOME"
        );
        assert_eq!(
            parts[2],
            PathBuf::from(&pinned_cargo).to_string_lossy(),
            "child sees the real CARGO_HOME"
        );
    }
    drop(guard);
    assert_eq!(std::env::var_os("HOME"), Some(real_home.clone()));
    assert_eq!(
        std::env::var_os("RUSTUP_HOME"),
        None,
        "absence is restored too"
    );
    assert_eq!(
        std::env::var_os("CARGO_HOME"),
        None,
        "absence is restored too"
    );

    // Present case: set values come back as they were.
    std::env::set_var("RUSTUP_HOME", &pinned_rustup);
    std::env::set_var("CARGO_HOME", &pinned_cargo);
    let guard = IsolatedHome::new();
    assert_eq!(std::env::var_os("RUSTUP_HOME"), Some(pinned_rustup.clone()));
    drop(guard);
    assert_eq!(std::env::var_os("HOME"), Some(real_home));
    assert_eq!(std::env::var_os("RUSTUP_HOME"), Some(pinned_rustup));
    assert_eq!(std::env::var_os("CARGO_HOME"), Some(pinned_cargo));

    // Leave the process as found.
    match real_rustup {
        Some(v) => std::env::set_var("RUSTUP_HOME", v),
        None => std::env::remove_var("RUSTUP_HOME"),
    }
    match real_cargo {
        Some(v) => std::env::set_var("CARGO_HOME", v),
        None => std::env::remove_var("CARGO_HOME"),
    }
}

#[test]
fn installed_program_path_follows_the_platform_name() {
    let skill = Path::new("una-skill");
    let bin_de = |ruta: &Path| {
        (
            ruta.parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            ruta.file_name().map(|n| n.to_string_lossy().into_owned()),
        )
    };
    assert_eq!(
        bin_de(&relay_core::fs::ruta_programa_instalado_para(
            skill, "windows"
        )),
        (Some("bin".to_string()), Some("relay.exe".to_string()))
    );
    for os in ["linux", "macos", "freebsd"] {
        assert_eq!(
            bin_de(&relay_core::fs::ruta_programa_instalado_para(skill, os)),
            (Some("bin".to_string()), Some("relay".to_string())),
            "{os}"
        );
    }
    assert_eq!(
        relay_core::fs::ruta_programa_instalado(skill),
        relay_core::fs::ruta_programa_instalado_para(skill, std::env::consts::OS)
    );
}
