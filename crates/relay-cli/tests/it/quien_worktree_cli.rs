//! GESTION-DESDE-WORKTREE: `relay quien` desde un worktree git enlazado
//! sin `local.toml` propio (es gitignored: un worktree nuevo no lo trae)
//! responde la misma gestión que desde el checkout principal.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::testkit::repo::{git, quoted_path, Repo};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;

struct Mundo {
    _repo: Repo,
    app: PathBuf,
    gestion: PathBuf,
    otra: PathBuf,
    efimero: PathBuf,
}

fn mundo() -> Mundo {
    let repo = Repo::new().expect("repo");
    let app = repo.app().to_path_buf();
    let gestion = repo.base().join("gestion");
    let otra = repo.base().join("otra");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
    std::fs::create_dir_all(otra.join("inbox")).expect("otra inbox");
    // La gestión vive solo en el `local.toml` (no versionado) del
    // checkout principal: el worktree real nace sin él.
    std::fs::create_dir_all(app.join(".agent-relay")).expect("config app");
    std::fs::write(
        app.join(".agent-relay/local.toml"),
        format!("gestion = {}\n", quoted_path(&gestion)),
    )
    .expect("local app");
    let efimero = repo.base().join("efimero");
    git::run(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "efimero-prueba",
            efimero.to_str().expect("utf8"),
            "main",
        ],
    );
    assert!(
        !efimero.join(".agent-relay/local.toml").exists(),
        "el worktree nace sin local.toml"
    );
    Mundo {
        _repo: repo,
        app,
        gestion,
        otra,
        efimero,
    }
}

fn quien(desde: &Path, env: &[(&str, &Path)]) -> Output {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("quien")
        .arg(desde)
        .env_remove("AGENT_RELAY_GESTION")
        .env_remove("GESTION")
        .env_remove("AGENT_RELAY_BUZON")
        .env_remove("AGENT_RELAY_SESION")
        .env_remove("AGENT_RELAY_AGENTE");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("relay runs")
}

fn inbox(out: &Output) -> PathBuf {
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], Value::Null);
    // As a path, never as text: the product preserves the spelling it was
    // given, so separators may differ (`C:/x\inbox` vs `C:\x\inbox`).
    PathBuf::from(json["inbox"].as_str().expect("inbox"))
}

#[test]
fn quien_desde_un_worktree_sin_local_responde_la_gestion_del_checkout_principal() {
    let m = mundo();
    let esperado = m.gestion.join("inbox");
    assert_eq!(inbox(&quien(&m.app, &[])), esperado);
    assert_eq!(inbox(&quien(&m.efimero, &[])), esperado);
}

#[test]
fn quien_desde_un_worktree_con_local_propio_y_con_entorno() {
    let m = mundo();
    std::fs::create_dir_all(m.efimero.join(".agent-relay")).expect("config efimero");
    std::fs::write(
        m.efimero.join(".agent-relay/local.toml"),
        format!("gestion = {}\n", quoted_path(&m.otra)),
    )
    .expect("local efimero");
    // El `local.toml` propio gana sobre el del principal.
    assert_eq!(inbox(&quien(&m.efimero, &[])), m.otra.join("inbox"));
    // Y el entorno gana sobre el `local.toml` propio.
    assert_eq!(
        inbox(&quien(&m.efimero, &[("AGENT_RELAY_GESTION", &m.gestion)])),
        m.gestion.join("inbox")
    );
}

#[test]
fn quien_desde_un_worktree_sin_gestion_en_ningun_lado_falla_como_hoy() {
    let m = mundo();
    std::fs::remove_file(m.app.join(".agent-relay/local.toml")).expect("sin local principal");
    let out = quien(&m.efimero, &[]);
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let carpeta = m.efimero.join("inbox");
    // The message preserves the path's spelling; compare modulo separator.
    let stderr_norm = stderr.replace('\\', "/");
    let carpeta_norm = carpeta.display().to_string().replace('\\', "/");
    assert!(
        stderr_norm.contains(&format!("no existe la carpeta de buzones {carpeta_norm}")),
        "{stderr}"
    );
}
