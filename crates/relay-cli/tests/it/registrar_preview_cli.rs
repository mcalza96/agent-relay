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
