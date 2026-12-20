//! `dist publish` parity with `scripts/dist/publish.py` (RUST-92-DIST, part A).
//!
//! Replaces `scripts/tests/integration/dist/test_publicar.py`: the owner
//! gate, the main-refusal, the repeated-tag refusal and the happy path
//! (fake forge, no network) now live here.

#![allow(clippy::expect_used)]

use relay_dist::forge::FakeForge;
use relay_dist::publish;
use std::path::Path;

fn repo() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn armar(dir: &Path) -> String {
    // testkit::git::escribir does not mkdir parents: pre-create them.
    for d in ["scripts", "scripts/cli"] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    let head = relay_core::testkit::repo::git::init(
        dir,
        "scripts/relay.py",
        "def main(argv=None):\n    return 0\n",
    )
    .expect("repo");
    relay_core::testkit::repo::git::commit_file(dir, "scripts/cli/relay.py", "MAIN = 1\n", "suma")
        .expect("cometer");
    // Bug 1 (PY-REFS-RESIDUO): checkout marker (untracked: invisible to the
    // dirt check and to `ls-files`).
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    corre(dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    head
}

fn corre(dir: &Path, args: &[&str]) -> String {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(salida.status.success(), "git {args:?}");
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

fn corta(dir: &Path) -> String {
    corre(dir, &["rev-parse", "--short", "HEAD"])
}

#[test]
fn sesion_distigue_dueno_dev_y_roles() {
    assert_eq!(
        publish::sesion_de(None, "PO", false, false, false),
        publish::Sesion::Dueno
    );
    assert_eq!(
        publish::sesion_de(Some(""), "PO", false, false, false),
        publish::Sesion::Dueno
    );
    assert_eq!(
        publish::sesion_de(Some("PM-x"), "PO", false, false, false),
        publish::Sesion::Dueno,
        "sin es_pm el buzon no firma"
    );
    assert_eq!(
        publish::sesion_de(None, "PO", false, true, false),
        publish::Sesion::Marcada {
            rol: "dev".to_string(),
            detalle: "worktree-dev".to_string(),
        }
    );
    assert_eq!(
        publish::sesion_de(None, "PO", false, false, true),
        publish::Sesion::Marcada {
            rol: "dev".to_string(),
            detalle: "worktree-dev".to_string(),
        }
    );
    assert_eq!(
        publish::sesion_de(Some("PO"), "PO", false, false, false),
        publish::Sesion::Marcada {
            rol: "po".to_string(),
            detalle: "AGENT_RELAY_BUZON".to_string(),
        }
    );
    assert_eq!(
        publish::sesion_de(Some("PM-calidad"), "PO", true, false, false),
        publish::Sesion::Marcada {
            rol: "pm".to_string(),
            detalle: "AGENT_RELAY_BUZON".to_string(),
        }
    );
}

#[test]
fn puerta_solo_dueno() {
    assert!(publish::exigir_dueno(&publish::Sesion::Dueno).is_ok());
    for sesion in [
        publish::Sesion::Marcada {
            rol: "dev".to_string(),
            detalle: "worktree-dev".to_string(),
        },
        publish::Sesion::Marcada {
            rol: "pm".to_string(),
            detalle: "AGENT_RELAY_BUZON".to_string(),
        },
    ] {
        let err = publish::exigir_dueno(&sesion).expect_err("rechaza");
        assert!(err.to_string().contains("publicar-solo-dueno"), "{err}");
    }
}

#[test]
fn en_main_compara_con_origin_main() {
    let base = repo();
    let (_bare, clon) =
        relay_core::testkit::repo::git::with_remote(base.path(), "pub").expect("remoto");
    let git = relay_git::GitCli;
    let head = corre(&clon, &["rev-parse", "HEAD"]);
    assert!(publish::esta_en_main(&git, &clon, &head).expect("en main"));
    relay_core::testkit::repo::git::commit_file(&clon, "nuevo.txt", "x\n", "avanza")
        .expect("avanza");
    let head2 = corre(&clon, &["rev-parse", "HEAD"]);
    assert!(!publish::esta_en_main(&git, &clon, &head2).expect("adelantado"));
    let solo = repo();
    relay_core::testkit::repo::git::init(solo.path(), "f.txt", "x\n").expect("repo");
    let head3 = corre(solo.path(), &["rev-parse", "HEAD"]);
    assert!(!publish::esta_en_main(&git, solo.path(), &head3).expect("sin remoto"));
}

#[test]
fn feliz_construye_y_crea_el_release() {
    let tmp = repo();
    armar(tmp.path());
    let version = corta(tmp.path());
    let salida = tmp.path().join("dist");
    std::fs::create_dir_all(&salida).expect("salida");
    let forge = FakeForge::default()
        .con(&format!("existe prueba/releases {version}"), Ok("no"))
        .con("crear", Ok(""));
    let hecho = publish::publicar(
        &relay_git::GitCli,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Dueno,
        },
    )
    .expect("publica");
    assert_eq!(hecho.tag, version);
    assert!(hecho.pyz.is_file());
    assert!(hecho.sha.is_file());
    let creados = forge.creados.borrow();
    assert_eq!(creados.len(), 1);
    assert_eq!(creados[0].0, "prueba/releases");
    assert_eq!(creados[0].1, version);
    assert!(
        creados[0].2.contains(&version),
        "notas por defecto: {}",
        creados[0].2
    );
}

#[test]
fn rechazos_antes_de_invocar_gh() {
    let tmp = repo();
    armar(tmp.path());
    let version = corta(tmp.path());
    let salida = tmp.path().join("dist");
    std::fs::create_dir_all(&salida).expect("salida");
    let git = relay_git::GitCli;
    // Sesión marcada: ni prepara.
    let forge = FakeForge::default();
    let err = publish::publicar(
        &git,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Marcada {
                rol: "dev".to_string(),
                detalle: "worktree-dev".to_string(),
            },
        },
    )
    .expect_err("dev");
    assert!(
        err.to_string()
            .contains("publicar-solo-dueno (dev, worktree-dev)"),
        "{err}"
    );
    // Tag repetido: sin build.
    let forge = FakeForge::default().con(&format!("existe prueba/releases {version}"), Ok("si"));
    let err = publish::publicar(
        &git,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Dueno,
        },
    )
    .expect_err("repetido");
    assert!(err.to_string().contains("ya existe"), "{err}");
    assert!(
        !salida.join("relay.pyz").exists(),
        "sin build con tag repetido"
    );
    // Fuera de main: sin build.
    corre(
        tmp.path(),
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let forge = FakeForge::default();
    let err = publish::publicar(
        &git,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Dueno,
        },
    )
    .expect_err("fuera de main");
    assert!(err.to_string().contains("origin/main"), "{err}");
    // Sucio: sin build.
    std::fs::write(tmp.path().join("scripts").join("relay.py"), "sucio\n").expect("ensucia");
    let err = publish::publicar(
        &git,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Dueno,
        },
    )
    .expect_err("sucio");
    assert!(err.to_string().contains("sucio"), "{err}");
}

#[test]
fn fallo_de_gh_create_falla_explicito() {
    let tmp = repo();
    armar(tmp.path());
    let version = corta(tmp.path());
    let salida = tmp.path().join("dist");
    std::fs::create_dir_all(&salida).expect("salida");
    let forge = FakeForge::default()
        .con(&format!("existe prueba/releases {version}"), Ok("no"))
        .con("crear", Err("denegado"));
    let err = publish::publicar(
        &relay_git::GitCli,
        &forge,
        &publish::Parametros {
            repo: tmp.path(),
            salida: &salida,
            gh: "gh",
            releases: "prueba/releases",
            notas: None,
            respaldo: None,
            sesion: &publish::Sesion::Dueno,
        },
    )
    .expect_err("create falla");
    assert!(err.to_string().contains("gh release create falló"), "{err}");
}

#[test]
fn informe_fija_las_tres_lineas() {
    let texto = publish::informe(
        "abc1234",
        "prueba/releases",
        Path::new("/salida/relay.pyz"),
        Path::new("/salida/relay-abc1234-macos.sha256"),
    );
    insta::assert_snapshot!(texto);
}
