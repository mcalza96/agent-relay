//! RUST-66 step 2 (MD-4): `relay dev_worktree cerrar --pedido` over a real
//! repository: a bare `origin`, the application checkout, the managed dev
//! worktree, its launch record and receipt. Replaces the Python unit tests
//! that drove `close.close` with doubles.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const ID: &str = "TK-1--PM-a--001";

fn correr(dir: &Path, prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "{prog} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    bin: PathBuf,
    tip: String,
}

impl Mundo {
    /// Application with `main` pushed to `origin`, and the request's worktree
    /// on `dev/<ID>` with one delivered commit, also pushed.
    fn nuevo() -> Result<Self, String> {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = std::fs::canonicalize(tmp.path()).map_err(|e| e.to_string())?;
        let (app, remoto) = (base.join("app"), base.join("origin.git"));
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&app).map_err(|e| e.to_string())?;
        correr(&base, "git", &["init", "-q", "--bare", "origin.git"])?;
        let remoto_s = remoto.to_string_lossy().to_string();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "core.hooksPath", "/dev/null"],
            &["remote", "add", "origin", &remoto_s],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["push", "-q", "origin", "main"],
            &["fetch", "-q", "origin"],
        ] {
            correr(&app, "git", args)?;
        }
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        let dir = base.join(".scrum-worktrees").join("app").join(ID);
        let rama = format!("dev/{ID}");
        let dir_s = dir.to_string_lossy().to_string();
        correr(
            &app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "main"],
        )?;
        std::fs::write(dir.join("hecho.txt"), "x").map_err(|e| e.to_string())?;
        correr(&dir, "git", &["add", "hecho.txt"])?;
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        correr(&dir, "git", &["push", "-q", "origin", &rama])?;
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        let app_s = app.to_string_lossy().to_string();
        let entry = json!({"id": ID, "project": app_s, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s, "session": "ses-1",
            "harness": "sin-lector"});
        let gitdir = app.join(".git").join("worktrees").join(ID);
        std::fs::write(gitdir.join("scrum-dev.json"), entry.to_string())
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n"))
            .map_err(|e| e.to_string())?;
        // The reap already processed the session: the close does not wait on it.
        std::fs::write(root.join(".lanzar").join(".aviso-dev"), "ses-1\n")
            .map_err(|e| e.to_string())?;
        let mut recibo = entry.clone();
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(tip);
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            recibo.to_string(),
        )
        .map_err(|e| e.to_string())?;
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        std::fs::write(bin.join("gh"), "#!/bin/sh\necho '[]'\n").map_err(|e| e.to_string())?;
        correr(&bin, "chmod", &["755", "gh"])?;
        Ok(Mundo {
            _tmp: tmp,
            app,
            root,
            dir,
            bin,
            tip,
        })
    }

    /// Fast-forwards `origin/main` to the delivered tip (the merge).
    fn integrar(&self) -> Result<String, String> {
        correr(
            &self.app,
            "git",
            &[
                "push",
                "-q",
                "origin",
                &format!("{}:refs/heads/main", self.tip),
            ],
        )?;
        correr(&self.app, "git", &["fetch", "-q", "origin"])?;
        Ok(self.tip.clone())
    }

    fn cerrar(&self, integrado: &str) -> (i32, String) {
        let ruta = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .env("PATH", ruta)
            .env("SCRUM_GESTION", self.root.parent().unwrap_or(&self.root))
            .env_remove("AGENT_RELAY_BUZON")
            .args([
                "dev_worktree",
                "cerrar",
                &self.root.to_string_lossy(),
                "--pedido",
                ID,
                "--integrado",
                integrado,
                "--completo",
            ])
            .output();
        match o {
            Ok(o) => (
                o.status.code().unwrap_or(-1),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            ),
            Err(e) => (-1, e.to_string()),
        }
    }

    fn recibo(&self) -> Value {
        std::fs::read_to_string(self.root.join(".lanzar").join(format!("{ID}.delivery")))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    }

    fn rama(&self, r: &str) -> bool {
        correr(&self.app, "git", &["rev-parse", "--verify", "-q", r]).is_ok()
    }
}

#[test]
fn a_merged_delivery_closes_and_retires_worktree_branch_and_remote_once() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "closed", "{recibo}");
    assert_eq!(recibo["verified"], json!(sha));
    assert!(!m.dir.exists(), "worktree retired");
    assert!(
        !m.rama(&format!("refs/heads/dev/{ID}")),
        "local branch deleted"
    );
    correr(&m.app, "git", &["fetch", "-q", "--prune", "origin"])?;
    assert!(
        !m.rama(&format!("refs/remotes/origin/dev/{ID}")),
        "remote branch deleted"
    );
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "a second close is a success: {salida}");
    assert_eq!(m.recibo(), recibo, "and changes nothing");
    Ok(())
}

#[test]
fn a_merged_delivery_without_worktree_still_closes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    assert!(!m.rama(&format!("refs/heads/dev/{ID}")));
    Ok(())
}

#[test]
fn a_vanished_worktree_outside_main_is_refused_and_nothing_is_deleted() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let mut recibo = m.recibo();
    recibo["preview"] = json!({"sin-preview": true});
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let main = correr(&m.app, "git", &["rev-parse", "refs/remotes/origin/main"])?;
    let (rc, salida) = m.cerrar(&main);
    assert_eq!(rc, 2);
    assert!(
        salida.contains("el worktree desapareció antes del cierre"),
        "{salida}"
    );
    assert_eq!(m.recibo()["status"], "delivered");
    assert!(m.rama(&format!("refs/heads/dev/{ID}")), "branch kept");
    Ok(())
}

#[test]
fn a_dirty_worktree_is_refused_and_kept() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    std::fs::write(m.dir.join("suelto.txt"), "y").map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2, "{salida}");
    assert!(m.dir.exists(), "dirty worktree kept");
    assert_eq!(m.recibo()["status"], "delivered");
    Ok(())
}

#[test]
fn an_integrated_sha_outside_origin_main_gets_the_recipe() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let (rc, salida) = m.cerrar(&m.tip);
    assert_eq!(rc, 2);
    assert!(salida.contains("--integrado"), "{salida}");
    assert!(m.dir.exists());
    Ok(())
}

#[test]
fn a_superseded_delivery_points_to_discard() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["superseded_by"] = json!("TK-1--PM-a--002");
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2);
    assert!(salida.contains("descartar --pedido"), "{salida}");
    Ok(())
}
