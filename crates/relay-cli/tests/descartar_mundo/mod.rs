//! Shared fixture of the `descartar` CLI tests: a real repository with
//! `origin`, the request's worktree with one commit, its launch record and
//! marker (no receipt).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ID: &str = "TK-1--PM-a--001";

pub fn correr(dir: &Path, prog: &str, args: &[&str]) -> String {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{prog} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub struct Mundo {
    _tmp: tempfile::TempDir,
    pub app: PathBuf,
    pub root: PathBuf,
    pub dir: PathBuf,
    pub entry: Value,
    pub tip: String,
}

impl Mundo {
    /// Application with `main` on `origin` and the request's worktree on
    /// `dev/<ID>` with one commit; launch record, marker, no receipt.
    pub fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        let app = base.join("app");
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        correr(&base, "git", &["init", "-q", "--bare", "origin.git"]);
        let remoto = base.join("origin.git").to_string_lossy().to_string();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "core.hooksPath", "/dev/null"],
            &["remote", "add", "origin", &remoto],
            &["commit", "-q", "--allow-empty", "-m", "base"],
            &["push", "-q", "origin", "main"],
            &["fetch", "-q", "origin"],
        ] {
            correr(&app, "git", args);
        }
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"]);
        let dir = base.join(".scrum-worktrees").join("app").join(ID);
        let rama = format!("dev/{ID}");
        let dir_s = dir.to_string_lossy().to_string();
        correr(
            &app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "main"],
        );
        std::fs::write(dir.join("hecho.txt"), "x").unwrap();
        correr(&dir, "git", &["add", "hecho.txt"]);
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"]);
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"]);
        let entry = json!({"id": ID, "project": app, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s, "session": "ses-1",
            "harness": "sin-lector", "ticket": "TK-1", "pm": "PM-a"});
        let marcador = json!({"id": ID, "project": app, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s});
        let gitdir = app.join(".git").join("worktrees").join(ID);
        std::fs::write(gitdir.join("scrum-dev.json"), marcador.to_string()).unwrap();
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
        // The reap already processed the session: retiring does not wait on it.
        std::fs::write(root.join(".lanzar").join(".aviso-dev"), "ses-1\n").unwrap();
        Mundo {
            _tmp: tmp,
            app,
            root,
            dir,
            entry,
            tip,
        }
    }

    pub fn entregar(&self, estado: &str) {
        let mut recibo = self.entry.clone();
        recibo["status"] = json!(estado);
        recibo["commit"] = json!(self.tip);
        std::fs::write(self.ruta(), recibo.to_string()).unwrap();
    }

    pub fn ruta(&self) -> PathBuf {
        self.root.join(".lanzar").join(format!("{ID}.delivery"))
    }

    pub fn descartar(&self, id: &str, motivo: &str) -> (i32, Value, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .env("SCRUM_GESTION", self.root.parent().unwrap())
            .env_remove("AGENT_RELAY_BUZON")
            .args([
                "dev_worktree",
                "descartar",
                &self.root.to_string_lossy(),
                "--pedido",
                id,
                "--motivo",
                motivo,
                "--completo",
            ])
            .output()
            .unwrap();
        let salida = String::from_utf8_lossy(&o.stdout).to_string();
        (
            o.status.code().unwrap_or(-1),
            serde_json::from_str(salida.trim()).unwrap_or(Value::Null),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    }

    pub fn recibo(&self) -> Value {
        std::fs::read_to_string(self.ruta())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    }

    pub fn rama(&self) -> bool {
        let r = format!("refs/heads/dev/{ID}");
        Command::new("git")
            .current_dir(&self.app)
            .args(["rev-parse", "--verify", "-q", &r])
            .output()
            .unwrap()
            .status
            .success()
    }
}

pub fn en_cola(m: &Mundo, nombre: &str, estado: &str) -> PathBuf {
    let ruta = m.root.join(".lanzar").join(nombre);
    let datos = json!({"id": "T-9--PM-a--001", "pm": "PM-a", "ticket": "T-9",
                       "status": estado, "project": m.app});
    std::fs::write(&ruta, datos.to_string()).unwrap();
    ruta
}
