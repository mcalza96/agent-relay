//! `relay status marcar`: a manual decision moves a row out of a derived
//! state. Only the new state is checked (the Python `status.marcar` rule);
//! a pending row can be dropped with a reason.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::process::Command;

fn relay() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn gestion_con_fila(estado: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let epica = dir.path().join("epic-x");
    std::fs::create_dir_all(&epica).unwrap();
    std::fs::write(
        epica.join("STATUS.md"),
        format!(
            "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | T-1 algo | PM-x | — | {estado} | — | — | 2026-12-09 |\n"
        ),
    )
    .unwrap();
    dir
}

fn marcar(gestion: &Path, estado: &str, nota: &str) -> std::process::Output {
    Command::new(relay())
        .args(["status", "marcar"])
        .arg(gestion)
        .args(["T-1", estado, "--nota", nota])
        .env("AGENT_RELAY_BUZON", "claude")
        .output()
        .unwrap()
}

#[test]
fn a_pending_row_can_be_dropped_with_a_reason() {
    let g = gestion_con_fila("pending 2026-12-09");
    let out = marcar(g.path(), "dropped", "superseded");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let status = std::fs::read_to_string(g.path().join("epic-x/STATUS.md")).unwrap();
    assert!(status.contains("| dropped"), "{status}");
}

/// PUE-3 (issue #2566 falla 4): a RAIZ naming the inbox itself must be
/// refused before any database opens under the nested root, naming the
/// gestion root and the exact fix (declaration, env, commands).
#[test]
fn marcar_with_an_inbox_root_is_refused_before_opening_the_db() {
    let g = gestion_con_fila("pending 2026-12-09");
    let inbox = g.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let out = Command::new(relay())
        .args(["status", "marcar"])
        .arg(&inbox)
        .args(["T-1", "dropped", "--nota", "superseded"])
        .env("AGENT_RELAY_BUZON", "claude")
        .env_remove("AGENT_RELAY_GESTION")
        .env_remove("GESTION")
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains(&g.path().display().to_string()), "{err}");
    assert!(err.contains("gestion = '<gestión externa>'"), "{err}");
    assert!(
        err.contains("AGENT_RELAY_GESTION=<gestión externa>"),
        "{err}"
    );
    assert!(err.contains("relay init <gestión externa>"), "{err}");
    assert!(err.contains("relay setup"), "{err}");
    assert!(
        !inbox.join("inbox").exists(),
        "no database under the nested root"
    );
}

#[test]
fn a_derived_state_is_still_never_written_by_hand() {
    let g = gestion_con_fila("pending 2026-12-09");
    let out = marcar(g.path(), "closed", "x");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("se deriva"));
}
