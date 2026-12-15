//! SONDEO through the binary: the guard calls `relay inbox sondeo` with
//! `--sesion` and `--comando`; both must parse as values (12-12: `--comando`
//! was missing, the call fell to usage and the guard never blocked).
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

fn sondeo(inbox: &std::path::Path, sesion: &str, cmd: &str) -> String {
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(["inbox", "sondeo"])
        .arg(inbox)
        .args(["--sesion", sesion, "--comando", cmd])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn the_binary_refuses_the_same_probe_twice_without_news() {
    let tmp = tempfile::tempdir().unwrap();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes.
    std::fs::create_dir_all(tmp.path().join(".relay")).unwrap();
    let probe = "gh pr view 1601 --json state";
    assert_eq!(sondeo(tmp.path(), "ses_a", probe), "ok");
    assert!(sondeo(tmp.path(), "ses_a", probe).starts_with("sondeo "));
    assert_eq!(sondeo(tmp.path(), "ses_a", "git status --short"), "ok");
}
