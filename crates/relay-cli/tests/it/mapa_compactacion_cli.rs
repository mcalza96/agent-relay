//! MAPA-COMPACTACION: `relay mapa-compactacion` prints
//! `## Mapa de lo que ya cambiaste` over the worktree's changed files
//! once after a compaction, and nothing on a second pass. Driven
//! through the real binary against a scratch HOME (opencode store with
//! one compaction row), so on `main` without the subcommand these
//! tests fail by assertion on the result, not by compilation.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Mundo {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    wt: PathBuf,
    inbox: PathBuf,
    base: String,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base_dir = relay_core::fs::canonical(tmp.path()).unwrap();
        let home = base_dir.join("home");
        let wt = base_dir.join("wt");
        let inbox = base_dir.join("inbox");
        std::fs::create_dir_all(wt.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(&inbox).unwrap();
        // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes.
        std::fs::create_dir_all(inbox.join(".relay")).unwrap();
        std::fs::create_dir_all(home.join(".local/share/opencode")).unwrap();
        std::fs::write(
            wt.join(".agent-relay").join("proyecto.toml"),
            "[mapa]\ncomando = \"true\"\ncompactacion = \"echo MAPA {files}\"\nmax_chars = 4000\ntimeout_s = 10\n",
        )
        .unwrap();
        git(&wt, &["init", "-q", "-b", "main"]);
        git(&wt, &["config", "user.email", "t@example.test"]);
        git(&wt, &["config", "user.name", "T"]);
        git(&wt, &["config", "commit.gpgsign", "false"]);
        std::fs::write(wt.join("a.rs"), "a0\n").unwrap();
        std::fs::write(wt.join("b.rs"), "b0\n").unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-qm", "base"]);
        let base = git(&wt, &["rev-parse", "HEAD"]);
        std::fs::write(wt.join("a.rs"), "a1\n").unwrap();
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-qm", "a"]);
        std::fs::write(wt.join("b.rs"), "b1\n").unwrap();
        // Scratch opencode store: ses-1 compacted just now.
        let ahora_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let db =
            rusqlite::Connection::open(home.join(".local/share/opencode/opencode.db")).unwrap();
        db.execute(
            "CREATE TABLE session_message (session_id TEXT, type TEXT, time_created INTEGER)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_message VALUES ('ses-1', 'compaction', ?1)",
            [ahora_ms],
        )
        .unwrap();
        Mundo {
            _tmp: tmp,
            home,
            wt,
            inbox,
            base,
        }
    }

    fn consultar(&self, sesion: &str) -> (bool, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .env("HOME", &self.home)
            .args([
                "mapa-compactacion",
                &self.inbox.to_string_lossy(),
                "--sesion",
                sesion,
                "--worktree",
                &self.wt.to_string_lossy(),
                "--base",
                &self.base,
            ])
            .output()
            .expect("relay runs");
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
        )
    }
}

#[test]
fn compacted_dev_session_gets_the_map_once() {
    let m = Mundo::nuevo();
    let (ok, out) = m.consultar("ses-1");
    assert!(ok, "the consulta exits 0");
    assert!(
        out.starts_with("## Mapa de lo que ya cambiaste"),
        "una sesión compactada con 2 archivos cambiados recibe la sección: {out}"
    );
    assert!(out.contains("MAPA a.rs b.rs"), "{out}");
    let (ok, out2) = m.consultar("ses-1");
    assert!(ok);
    assert_eq!(
        out2, "",
        "una segunda pasada sin compactación nueva no la repite"
    );
    let (ok, out3) = m.consultar("ses-nadie");
    assert!(ok);
    assert_eq!(out3, "", "sin compactación no hay sección");
}
