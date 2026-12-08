//! RUST-66 paso 2a: `relay dev_worktree registrar-preview` is native. The
//! engine half (observing the PR, never overwriting a real preview) is in
//! `relay-engine/tests/registro_preview.rs`; here only the CLI contract.

use std::path::{Path, PathBuf};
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

fn root() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).expect("dir");
    (tmp, root)
}

fn recibo(root: &Path, id: &str, datos: &serde_json::Value) {
    std::fs::write(
        root.join(".lanzar").join(format!("{id}.delivery")),
        datos.to_string(),
    )
    .expect("receipt");
}

/// Was the Python `--pedido`/`--linea` exclusive group of `cli/dev_worktree.py`.
#[test]
fn it_needs_exactly_one_of_pedido_or_linea() {
    let (_t, root) = root();
    let r = root.to_str().expect("utf8");
    for args in [
        vec!["dev_worktree", "registrar-preview", r],
        vec![
            "dev_worktree",
            "registrar-preview",
            r,
            "--pedido",
            "A",
            "--linea",
            "x",
        ],
    ] {
        let (code, _, err) = relay(&args);
        assert_eq!(code, 2, "{args:?}");
        assert!(err.contains("--pedido o --linea"), "{err}");
    }
}

/// A real preview is never overwritten, through the CLI too.
#[test]
fn a_real_preview_is_refused_and_exits_non_zero() {
    let (_t, root) = root();
    recibo(
        &root,
        "A",
        &serde_json::json!({"id": "A", "status": "delivered", "pr": 1, "preview": {"url": "x"}}),
    );
    let (code, _, err) = relay(&[
        "dev_worktree",
        "registrar-preview",
        root.to_str().expect("utf8"),
        "--pedido",
        "A",
    ]);
    assert_eq!(code, 2);
    assert!(err.contains("preview real"), "{err}");
}

/// `--linea` only takes live requests already integrated into the line: a
/// line with none records nothing and succeeds with an empty list.
#[test]
fn a_line_records_only_its_live_integrated_requests() {
    let (_t, root) = root();
    recibo(
        &root,
        "B",
        &serde_json::json!({"id": "B", "status": "delivered", "linea": "x"}),
    );
    recibo(
        &root,
        "C",
        &serde_json::json!({"id": "C", "status": "closed", "linea": "x", "linea_integrada": "abc"}),
    );
    let (code, out, err) = relay(&[
        "dev_worktree",
        "registrar-preview",
        root.to_str().expect("utf8"),
        "--linea",
        "x",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "[]");
}
