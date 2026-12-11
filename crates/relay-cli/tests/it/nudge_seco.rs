//! T1D-NUDGE-SECO: `relay mandate nudge` without `--send` is a dry consult.
//! It hands back the reason that would be pushed and the current count, and
//! writes nothing, so dry consults never spend the push cap. With `--send`
//! the real record behaves as before, including the cap.

use std::path::{Path, PathBuf};
use std::process::Command;

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).unwrap();
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    dir
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

/// Opens a mandate whose next work is always in reach (the epic board does
/// not exist, so the next list is the "write the next ones" row).
fn preparar(nombre: &str) -> (PathBuf, PathBuf) {
    let dir = temporal(nombre);
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "0"]);
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["mandate", "open", "--inbox"])
        .arg(&inbox)
        .args([
            "--by",
            "owner",
            "--to",
            "PO",
            "--words",
            "keep going",
            "--epic",
            "epic-x",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (inbox, repo)
}

fn nudge(inbox: &Path, enviar: bool) -> serde_json::Value {
    let mut hijo = Command::new(env!("CARGO_BIN_EXE_relay"));
    hijo.args(["mandate", "nudge", "--inbox"]).arg(inbox);
    hijo.args(["--to", "PO"]);
    if enviar {
        hijo.arg("--send");
    }
    let out = hijo.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Rows of `mandate.nudged` in the inbox event log.
fn empujes(inbox: &Path) -> i64 {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo = 'mandate.nudged'",
        [],
        |f| f.get(0),
    )
    .unwrap()
}

#[test]
fn dry_consults_spend_no_cap_and_the_next_send_pushes_normally() {
    let (inbox, _repo) = preparar("nudge-seco");
    // More dry consults than the cap (TOPE_EMPUJES = 2): each hands back the
    // reason with the current count, and none writes.
    for _ in 0..3 {
        let seco = nudge(&inbox, false);
        assert!(seco["nudge"].is_string(), "{seco}");
        assert_eq!(seco["nudges"], 0, "{seco}");
        assert!(seco.get("stalled").is_none(), "{seco}");
    }
    assert_eq!(empujes(&inbox), 0);
    // The first real send after the dry consults is a normal push, not the cap.
    let envio = nudge(&inbox, true);
    assert!(envio["nudge"].is_string(), "{envio}");
    assert!(envio.get("stalled").is_none(), "{envio}");
    assert_eq!(empujes(&inbox), 1);
}

#[test]
fn repeated_sends_without_progress_still_hit_the_cap() {
    let (inbox, _repo) = preparar("nudge-tope");
    for i in 0..2 {
        let envio = nudge(&inbox, true);
        assert!(envio["nudge"].is_string(), "send {i}: {envio}");
    }
    let tope = nudge(&inbox, true);
    assert_eq!(tope["nudge"], serde_json::Value::Null, "{tope}");
    assert!(tope["stalled"].is_string(), "{tope}");
    assert_eq!(empujes(&inbox), 3);
}
