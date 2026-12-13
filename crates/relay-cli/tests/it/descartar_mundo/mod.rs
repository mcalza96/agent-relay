//! Shared fixture of the `descartar` CLI tests: a real repository with
//! `origin`, the request's worktree with one commit, its launch record and
//! marker (no receipt).
//!
//! Single-binary note: seven `it/*.rs` parents include this file via
//! `#[path]`, so clippy sees one file as seven modules (`duplicate_mod`).
//! That mirrors the old layout (each test binary compiled its own copy);
//! the allow keeps the shared fixture warning-free.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::duplicate_mod
)]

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

/// Forgets every finished-dev mark: the session reads as unprocessed again.
pub fn desmarcar(root: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute("DELETE FROM aviso_dev", []).unwrap();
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
        relay_log::notice::mark_dev(
            &relay_log::conectar(&relay_log::ruta_db(&root)).unwrap(),
            "ses-1",
            "2026-01-01 00:00 +0000",
        )
        .unwrap();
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

    pub fn descartar(&self, id: &str, causa: &str) -> (i32, Value, String) {
        self.cli(&["descartar", "--pedido", id, "--causa", causa])
    }

    /// `relay dev_worktree <accion> <root> <resto…> --completo` from the app.
    pub fn cli(&self, args: &[&str]) -> (i32, Value, String) {
        let root = self.root.to_string_lossy().to_string();
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .env("SCRUM_GESTION", self.root.parent().unwrap())
            .env_remove("AGENT_RELAY_BUZON")
            .arg("dev_worktree")
            .arg(args[0])
            .arg(&root)
            .args(&args[1..])
            .arg("--completo")
            .output()
            .unwrap();
        let salida = String::from_utf8_lossy(&o.stdout).to_string();
        (
            o.status.code().unwrap_or(-1),
            serde_json::from_str(salida.trim()).unwrap_or(Value::Null),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    }

    /// Current receipt: the `recibos` row first (FUENTE-UNICA-R4: staging
    /// writes a legacy file, the operation under test projects the row);
    /// the staged file only when no row exists yet.
    pub fn recibo(&self) -> Value {
        if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&self.root)) {
            if let Ok(pid) = relay_core::ids::PedidoId::nuevo(ID) {
                if let Ok(Some(v)) = relay_log::mostrar_recibo(&base, &self.root, &pid) {
                    return v;
                }
            }
        }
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

/// Opens line `x` (`pm/x`, locked worktree, `.lineas/x.json`) and puts the
/// request in it, with `otros` launched in the same line.
pub fn con_linea(m: &mut Mundo, otros: &[Value]) {
    let base = m.root.parent().unwrap().parent().unwrap().to_path_buf();
    let dir = base.join("linea-x");
    let dir_s = dir.to_string_lossy().to_string();
    correr(
        &m.app,
        "git",
        &["worktree", "add", "-q", "-b", "pm/x", &dir_s, "main"],
    );
    correr(
        &m.app,
        "git",
        &["worktree", "lock", "--reason", "línea abierta", &dir_s],
    );
    let ln = json!({"id": "linea-x", "linea": "x", "pm": "PM-a", "project": m.app,
                    "branch": "pm/x", "base": m.entry["base"], "gestion": m.entry["gestion"],
                    "directory": dir_s});
    let gitdir = m.app.join(".git").join("worktrees").join("linea-x");
    std::fs::write(gitdir.join("scrum-dev.json"), ln.to_string()).unwrap();
    std::fs::create_dir_all(m.root.join(".lineas")).unwrap();
    std::fs::write(m.root.join(".lineas").join("x.json"), ln.to_string()).unwrap();
    m.entry["linea"] = json!("x");
    let log: String = std::iter::once(&m.entry)
        .chain(otros)
        .map(|e| format!("{e}\n"))
        .collect();
    std::fs::write(m.root.join(".lanzar").join("log"), log).unwrap();
}

pub fn linea(m: &Mundo) -> Value {
    let t = std::fs::read_to_string(m.root.join(".lineas").join("x.json")).unwrap();
    serde_json::from_str(&t).unwrap()
}
