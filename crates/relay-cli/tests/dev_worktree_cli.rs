//! RUST-66 paso 2 (A2): `relay dev_worktree linea podar-remotas|sincronizar`
//! is served by the binary. No `unwrap`/`expect`: failures are asserted.

use std::path::PathBuf;
use std::process::Command;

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

#[test]
fn prune_with_no_lines_answers_empty_lists() {
    let dir = tempfile::tempdir().map_err(|e| e.to_string());
    let Ok(dir) = dir else {
        panic!("tempdir");
    };
    let root = dir.path().to_string_lossy().to_string();
    let (code, out, err) = relay(&["dev_worktree", "linea", "podar-remotas", &root]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap_or_default();
    assert_eq!(v, serde_json::json!({"borradas": [], "conservadas": []}));
}

/// Replaces `test_rama_linea_remota.test_cli_pasa_la_linea`: `--linea` reaches
/// the prune (an invalid name is rejected by it, not ignored).
#[test]
fn prune_passes_the_line_name() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&[
        "dev_worktree",
        "linea",
        "podar-remotas",
        &root,
        "--linea",
        "../fuera",
    ]);
    assert_eq!(code, 2, "an invalid line name fails: {err}");
    assert!(err.starts_with("error: "), "{err}");
}

#[test]
fn sync_requires_a_line() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "linea", "sincronizar", &root]);
    assert_eq!(code, 2);
    assert!(err.contains("linea sincronizar requiere --linea"), "{err}");
}
