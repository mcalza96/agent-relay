//! RUST-66 tramo 3b: `relay dev_worktree linea descartar` is native. Replaces the
//! Python `test_linea_descartar` and the `discard_line` cases of
//! `test_linea_cierre_limpio`: real git, a bare remote, no GitHub (no PR on record).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn relay(args: &[&str]) -> (i32, String, String) {
    match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(args)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .expect("git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Linea {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    bare: PathBuf,
    dir: PathBuf,
}

/// An app repo with a bare `origin`, and the `repost` line in its own worktree.
fn linea(extra: Value) -> Linea {
    let tmp = tempfile::tempdir().expect("tmp");
    let (repo, bare, root) = (
        tmp.path().join("app"),
        tmp.path().join("remote.git"),
        tmp.path().join("inbox"),
    );
    for d in [root.join(".lineas"), root.join(".lanzar"), repo.clone()] {
        std::fs::create_dir_all(d).expect("dir");
    }
    git(
        tmp.path(),
        &["init", "-q", "--bare", bare.to_str().expect("utf8")],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            &relay_core::fs::url_git_local(&bare),
        ],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    let dir = tmp.path().join("linea-repost");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "pm/repost",
            dir.to_str().expect("utf8"),
        ],
    );
    // The marker `linea abrir` leaves in the worktree's gitdir (identity check).
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]);
    let propio = relay_core::fs::canonical(&dir).expect("canonical");
    let marca = json!({"directory": propio, "branch": "pm/repost"});
    std::fs::write(Path::new(&gitdir).join("scrum-dev.json"), marca.to_string()).expect("marker");
    let mut ln = json!({"linea": "repost", "project": repo, "branch": "pm/repost",
                        "directory": dir, "pm": "PM-test",
                        "base": git(&repo, &["rev-parse", "main"])});
    if let (Some(m), Some(e)) = (ln.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    std::fs::write(root.join(".lineas/repost.json"), ln.to_string()).expect("write");
    Linea {
        _tmp: tmp,
        root,
        repo,
        bare,
        dir,
    }
}

impl Linea {
    fn descartar(&self, motivo: &str) -> (i32, String, String) {
        let root = self.root.to_str().expect("utf8");
        relay(&[
            "dev_worktree",
            "linea",
            "descartar",
            root,
            "--linea",
            "repost",
            "--motivo",
            motivo,
            "--completo",
        ])
    }
    fn registro(&self) -> Value {
        // FUENTE-UNICA-S8: the record lives in eventos.db.
        relay_request::lineas::leer(&self.root, "repost").expect("read")
    }
    fn ramas(&self, patron: &str) -> String {
        git(&self.repo, &["branch", "--list", patron])
    }
}

/// Was `test_sin_remoto_guarda_sha_final_sin_archivar` and
/// `test_descartar_no_crea_archive_y_guarda_sha`.
#[test]
fn a_local_only_tip_is_recorded_and_nothing_is_archived() {
    let l = linea(json!({}));
    git(
        &l.dir,
        &["commit", "-q", "--allow-empty", "-m", "solo local"],
    );
    let tip = git(&l.dir, &["rev-parse", "HEAD"]);
    let (code, out, err) = l.descartar("local");
    assert_eq!(code, 0, "{err}");
    let r: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(r["motivo"], json!("local"));
    assert_eq!(r["sha_final"], json!(tip));
    assert_eq!(l.registro(), r);
    for k in ["sha_remoto", "archivada", "archivo_sha"] {
        assert!(r.get(k).is_none(), "{k}: {r}");
    }
    assert!(!l.dir.exists());
    assert_eq!(l.ramas("pm/repost"), "");
    // RETIRO-SIN-PERDER-COMMITS: the local-only tip is not deleted; it
    // moves aside under refs/respaldo so no commit loses its only ref.
    let rescate = format!("refs/respaldo/lineas/pm/repost-{}", &tip[..12]);
    assert_eq!(git(&l.repo, &["rev-parse", &rescate]), tip);
    assert_eq!(r["rama-rescatada"], json!(rescate));
    assert_eq!(l.ramas("archive/*"), "");
    assert_eq!(git(&l.bare, &["for-each-ref", "refs/heads/archive"]), "");
}

/// Was `test_sin_remoto_linea_nueva_registra_tip_real_sin_archivar`.
#[test]
fn a_fresh_line_records_main_as_its_tip() {
    let l = linea(json!({}));
    let main = git(&l.repo, &["rev-parse", "main"]);
    let (code, out, err) = l.descartar("vacía");
    assert_eq!(code, 0, "{err}");
    let r: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(r["sha_final"], json!(main));
    assert!(r.get("sha_remoto").is_none());
}

/// Was `test_descarta_con_remoto_divergente_guarda_ambos_sha_sin_archivar`.
#[test]
fn a_divergent_remote_keeps_both_tips_and_the_remote_branch() {
    let l = linea(json!({}));
    git(&l.repo, &["checkout", "-q", "-b", "caso-remoto", "main"]);
    git(
        &l.repo,
        &["commit", "-q", "--allow-empty", "-m", "historia remota"],
    );
    let remoto = git(&l.repo, &["rev-parse", "HEAD"]);
    git(
        &l.repo,
        &["push", "-q", "origin", "caso-remoto:refs/heads/pm/repost"],
    );
    git(&l.repo, &["checkout", "-q", "main"]);
    git(&l.repo, &["fetch", "-q", "origin"]);
    git(
        &l.dir,
        &["commit", "-q", "--allow-empty", "-m", "commit local"],
    );
    let local = git(&l.dir, &["rev-parse", "HEAD"]);
    let (code, out, err) = l.descartar("preservar");
    assert_eq!(code, 0, "{err}");
    let r: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(r["sha_final"], json!(local));
    assert_eq!(r["sha_remoto"], json!(remoto));
    assert!(
        r["rama-remota"]
            .as_str()
            .is_some_and(|m| m.contains("no se borra")),
        "{r}"
    );
    assert!(!l.dir.exists());
    assert_eq!(l.ramas("pm/repost"), "");
    // RETIRO-SIN-PERDER-COMMITS: the local tip is not deleted; it moves
    // aside under refs/respaldo next to the kept remote branch.
    let rescate = format!("refs/respaldo/lineas/pm/repost-{}", &local[..12]);
    assert_eq!(git(&l.repo, &["rev-parse", &rescate]), local);
    assert_eq!(r["rama-rescatada"], json!(rescate));
    assert_eq!(git(&l.bare, &["rev-parse", "refs/heads/pm/repost"]), remoto);
    assert_eq!(git(&l.bare, &["for-each-ref", "refs/heads/archive"]), "");
    git(&l.repo, &["cat-file", "-e", &local]);
}

/// Was `test_descartar_linea_sincronizada`: a synced line (main merged in, the
/// record's base now stale) still discards.
#[test]
fn a_synced_line_discards_with_a_stale_base() {
    let l = linea(json!({}));
    std::fs::write(l.repo.join("g"), "nuevo\n").expect("write");
    git(&l.repo, &["add", "g"]);
    git(&l.repo, &["commit", "-q", "-m", "avance en main"]);
    git(
        &l.dir,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Sincroniza pm/repost con main",
            "main",
        ],
    );
    let tip = git(&l.dir, &["rev-parse", "HEAD"]);
    let (code, out, err) = l.descartar("sincronizada");
    assert_eq!(code, 0, "{err}");
    let r: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(r["sha_final"], json!(tip));
    assert!(!l.dir.exists());
    assert_eq!(l.ramas("archive/*"), "");
}

/// Was `test_descartar_completa_retiro_de_cerrada`: a `closed` record whose
/// branch and worktree survived is retired, not refused.
#[test]
fn a_closed_record_with_live_leftovers_is_retired() {
    let l = linea(json!({"closed": "x", "estado": "cerrada"}));
    let (code, out, err) = l.descartar("retiro de restos");
    assert_eq!(code, 0, "{err}");
    let r: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(r["motivo"], json!("retiro de restos"));
    assert!(r.get("sha_final").is_some());
    assert!(!l.dir.exists());
    assert_eq!(l.ramas("pm/repost"), "");
}

/// The dev of an integrated request must be idle: without a launch on record
/// the discard is refused before anything is retired.
#[test]
fn an_integrated_request_without_a_launch_refuses_and_keeps_the_line() {
    let l = linea(json!({}));
    let d = json!({"id": "T-1--PM-test--1", "linea": "repost", "status": "delivered",
                   "linea_integrada": true, "pr": 7});
    std::fs::write(
        l.root.join(".lanzar/T-1--PM-test--1.delivery"),
        d.to_string(),
    )
    .expect("write");
    let (code, _, err) = l.descartar("motivo");
    assert_ne!(code, 0);
    assert!(
        err.contains("pedido sin lanzamiento único registrado"),
        "{err}"
    );
    assert!(l.dir.exists());
    assert_ne!(l.ramas("pm/repost"), "");
    assert!(l.registro().get("motivo").is_none());
}

/// Was the argument checks of the Python `linea descartar`.
#[test]
fn line_and_reason_are_required_and_an_unknown_line_is_refused() {
    let l = linea(json!({}));
    let root = l.root.to_str().expect("utf8");
    let (code, _, err) = relay(&["dev_worktree", "linea", "descartar", root, "--motivo", "m"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("linea descartar requiere --linea"), "{err}");
    let (_, _, err) = relay(&[
        "dev_worktree",
        "linea",
        "descartar",
        root,
        "--linea",
        "repost",
    ]);
    assert!(
        err.contains("linea descartar exige --motivo no vacío"),
        "{err}"
    );
    let (_, _, err) = relay(&[
        "dev_worktree",
        "linea",
        "descartar",
        root,
        "--linea",
        "otra",
        "--motivo",
        "m",
    ]);
    assert!(err.contains("la línea otra no existe"), "{err}");
    let (_, _, err) = l.descartar("   ");
    assert!(
        err.contains("linea descartar exige --motivo no vacío"),
        "{err}"
    );
}
