//! `relay away|publicar|update|build|trinquete` answer natively (RUST-DIST-AWAY).
//!
//! The window cycle runs with an empty `RELAY_REPO` far from any checkout:
//! had these commands still routed to Python, the router would fail to find
//! `scripts/cli/relay.py`. `merge` without a window refuses before any `gh`
//! call, so it needs no network either.

#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn corre(args: &[&str], cwd: &std::path::Path) -> (i32, String, String) {
    let salida = Command::new(binario())
        .args(args)
        .current_dir(cwd)
        .env("RELAY_REPO", "/inexistente")
        .env_remove("AGENT_RELAY_BUZON")
        .output()
        .expect("el binario relay corre");
    (
        salida.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

fn buzon() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

#[test]
fn ciclo_abrir_ver_estado_cerrar() {
    let tmp = buzon();
    let inbox = tmp.path().join("PO-1.md");
    std::fs::write(&inbox, "buzon\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    let (codigo, salida, _) = corre(&["away", "status", &inbox], tmp.path());
    assert_eq!(codigo, 0, "{salida}");
    assert!(salida.contains("away window closed"), "{salida}");
    let (codigo, salida, _) = corre(&["away", "on", &inbox, "--until", "06:00"], tmp.path());
    assert_eq!(codigo, 0, "{salida}");
    assert!(salida.contains("away window open until"), "{salida}");
    let (codigo, salida, _) = corre(&["away", "status", &inbox], tmp.path());
    assert_eq!(codigo, 0, "{salida}");
    assert!(salida.contains("away window open until"), "{salida}");
    let (codigo, salida, _) = corre(&["away", "off", &inbox], tmp.path());
    assert_eq!(codigo, 0, "{salida}");
    assert!(salida.contains("away window closed"), "{salida}");
}

// Unix only: the `gh` double is a `#!/bin/sh` script and Windows cannot
// exec it as a program (no `.exe`/`.cmd` equivalent yet).
#[cfg(unix)]
#[test]
fn fusion_sin_ventana_rechaza_antes_del_gate() {
    let tmp = buzon();
    let mundo = relay_core::testkit::repo::Repo::nuevo().unwrap();
    let repo = mundo.app().to_path_buf();
    mundo.git(&["checkout", "-qb", "PO-1/fix"]).unwrap();
    mundo
        .git(&["push", "-q", "origin", "main", "PO-1/fix"])
        .unwrap();
    let head = mundo.git(&["rev-parse", "HEAD"]).unwrap();
    let inbox = tmp.path().join("PO-1.md");
    std::fs::write(&inbox, "buzon\n").expect("inbox");
    let inbox = inbox.to_string_lossy().into_owned();
    // `gh` falso: solo responde `pr view`.
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let simulado = format!(
        "#!/bin/sh\nif [ \"$1\" = pr ] && [ \"$2\" = view ]; then\nprintf '{{\"headRefName\":\"PO-1/fix\",\"headRefOid\":\"{head}\",\"body\":\"\"}}'\nelse\necho 'gh falso: no' >&2\nexit 1\nfi\n"
    );
    std::fs::write(bin.join("gh"), simulado).expect("gh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ruta = bin.join("gh");
        let mut permisos = std::fs::metadata(&ruta).expect("meta").permissions();
        permisos.set_mode(0o755);
        std::fs::set_permissions(&ruta, permisos).expect("x");
    }
    let salida = Command::new(binario())
        .args([
            "away",
            "merge",
            &inbox,
            "--pr",
            "7",
            "--project",
            &repo.to_string_lossy(),
        ])
        .current_dir(tmp.path())
        .env("RELAY_REPO", "/inexistente")
        .env(
            "PATH",
            format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env_remove("AGENT_RELAY_BUZON")
        .output()
        .expect("el binario relay corre");
    let codigo = salida.status.code().unwrap_or(-1);
    let error = String::from_utf8_lossy(&salida.stderr).into_owned();
    assert_eq!(codigo, 1, "{error}");
    assert!(
        error.contains("away window closed: the owner merges"),
        "{error}"
    );
}

#[test]
fn mal_uso_es_dos() {
    let tmp = buzon();
    for args in [
        vec!["away"],
        vec!["away", "vuela", "x"],
        vec!["away", "on", "x"],
        vec!["away", "merge", "x"],
        vec!["trinquete"],
        vec!["trinquete", "list", "solo-uno"],
    ] {
        let (codigo, _, _) = corre(&args, tmp.path());
        assert_eq!(codigo, 2, "{args:?}");
    }
}

#[test]
fn ayudas_responden_nativo() {
    let tmp = buzon();
    for args in [
        vec!["publicar", "--help"],
        vec!["update", "--help"],
        vec!["build", "--help"],
        vec!["install", "--help"],
        vec!["trinquete", "--help"],
    ] {
        let (codigo, salida, _) = corre(&args, tmp.path());
        assert_eq!(codigo, 0, "{args:?} {salida}");
        assert!(salida.contains("usage:"), "{args:?} {salida}");
    }
}
