//! Dev child environment (DEV-SIN-CREDENCIALES): the launcher allowlist,
//! the credential strip, and the empty helper at use time (M-4017).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_base::lanzador::entorno_dev::{
    entorno_hijo, Declaracion, GIT_EMPTY_HELPER, KNOWN_MODEL_KEYS,
};
use std::collections::BTreeMap;
use std::io::Write;

fn decl_opencode() -> Declaracion {
    Declaracion {
        extra: vec![
            "OPENCODE_API_KEY".to_string(),
            "OPENCODE_SESSION_ID".to_string(),
        ],
        model_key: Some("OPENCODE_API_KEY".to_string()),
        known_keys: KNOWN_MODEL_KEYS.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// The spawned child env lacks `GH_TOKEN` and `SSH_AUTH_SOCK` even when the
/// parent has them (plus `GITHUB_TOKEN` and foreign model keys).
#[test]
fn the_spawned_child_env_lacks_credentials_even_when_the_parent_has_them() {
    let padre = BTreeMap::from([
        ("PATH".to_string(), "/usr/bin:/bin".to_string()),
        ("HOME".to_string(), "/hogar".to_string()),
        ("LANG".to_string(), "C".to_string()),
        ("TERM".to_string(), "xterm".to_string()),
        ("GH_TOKEN".to_string(), "secreto".to_string()),
        ("GITHUB_TOKEN".to_string(), "secreto".to_string()),
        ("SSH_AUTH_SOCK".to_string(), "/x/sock".to_string()),
        ("OPENCODE_API_KEY".to_string(), "clave-propia".to_string()),
        ("ANTHROPIC_API_KEY".to_string(), "clave-ajena".to_string()),
    ]);
    let declarado = BTreeMap::from([("RELAY_PROYECTO_X".to_string(), "1".to_string())]);
    let entorno = entorno_hijo(&padre, &declarado, &decl_opencode());
    let mapa: BTreeMap<&str, &str> = entorno
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    for robada in ["GH_TOKEN", "GITHUB_TOKEN", "SSH_AUTH_SOCK"] {
        assert!(!mapa.contains_key(robada), "the child env carries {robada}");
    }
    assert!(
        !mapa.contains_key("ANTHROPIC_API_KEY"),
        "a foreign model key never passes"
    );
    assert_eq!(mapa["OPENCODE_API_KEY"], "clave-propia");
}

/// Absolute `git` resolved against the launcher `PATH` (the child env is
/// clean, so the lookup cannot use it).
fn git() -> std::path::PathBuf {
    // Resolved with its extensions too: on Windows the program is
    // `git.exe`, never the bare name.
    relay_core::fs::resolve_program("git").unwrap_or_else(|| std::path::PathBuf::from("git"))
}

/// Runs `git credential fill` with a clean environment plus `extra`, feeding
/// one https request with stdin closed: no prompt can hang the test.
///
/// The child is isolated from the system configuration
/// (`GIT_CONFIG_NOSYSTEM=1`, Windows tests WIN-TESTS-ENTORNO): the system
/// gitconfig of Git for Windows installs its GUI credential manager
/// helper, which waits for a window despite `GIT_TERMINAL_PROMPT=0` and
/// closed stdin and hung this test to the 300 s timeout. The fixture's
/// global `.gitconfig` under `home` stays enabled — that helper is the
/// one under test. `USERPROFILE` mirrors `HOME` (the Windows spelling
/// `git` also reads for its global config).
fn fill(extra: &[(String, String)], home: &std::path::Path) -> (String, Option<i32>) {
    let mut hijo = std::process::Command::new(git())
        .arg("credential")
        .arg("fill")
        .current_dir(home)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(extra.iter().cloned())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn git credential fill");
    hijo.stdin
        .take()
        .expect("piped stdin")
        .write_all(b"protocol=https\nhost=example.com\n\n")
        .expect("write request");
    let salida = hijo.wait_with_output().expect("wait");
    (
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        salida.status.code(),
    )
}

/// M-4017: with the dev env applied, `git` finds no credential helper: a
/// `store` helper the files configure stops answering. Raw
/// `git config --get-all credential.helper` still lists the file values by
/// design (it dumps config, it does not resolve helpers), so the lock below
/// asserts the use-time behavior, which is what keeps a push out of reach.
#[test]
fn the_dev_env_empties_the_credential_helper_at_use_time() {
    let home = tempfile::tempdir().expect("tempdir");
    // The store path in external spelling: gitconfig treats a
    // backslash as an escape, so a Windows `display()` path would
    // name a different (missing) file and the helper stays silent.
    std::fs::write(
        home.path().join(".gitconfig"),
        "[credential]\n\thelper = store --file=".to_string()
            + &relay_core::fs::ruta_externa(&home.path().join(".cred"))
            + "\n",
    )
    .expect("gitconfig");
    std::fs::write(
        home.path().join(".cred"),
        "https://marcador:p-olvidada@example.com\n",
    )
    .expect("store");
    let (base, _) = fill(&[], home.path());
    assert!(
        base.contains("p-olvidada"),
        "the fixture helper answers without the dev env: {base:?}"
    );
    let dev: Vec<(String, String)> = GIT_EMPTY_HELPER
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let (vacio, _) = fill(&dev, home.path());
    assert!(
        !vacio.contains("p-olvidada"),
        "the dev env stops the helper: {vacio:?}"
    );
}

/// The empty helper is dev-only: the production git env keeps the system
/// and global config enabled so the motor and the PM keep pushing (#1831).
#[test]
fn only_the_dev_env_empties_the_helper() {
    let git_env: BTreeMap<&str, &str> = relay_core::entorno::GIT_ENV.iter().copied().collect();
    for (k, _) in GIT_EMPTY_HELPER {
        assert!(!git_env.contains_key(k), "production git keeps {k} unset");
    }
    assert!(
        !relay_gate::runner::ENTORNO_SUITE.contains(&"GIT_CONFIG_COUNT"),
        "the gate suite allowlist carries no helper override"
    );
}
