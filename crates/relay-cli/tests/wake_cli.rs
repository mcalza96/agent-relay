//! RUST-55 R3: snapshot of `relay wake --help` (ticket criterion 1).
//!
//! The bare and `--help` shapes are native (`cmd::wake::is_native`); every
//! flag shape (`--pm`, `--activos`, `--instala-barrido`, `--reap`) still
//! routes to the Python adapter driver (owned by RUST-91B), so this test
//! pins only the native help and never touches a live mailbox.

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
fn wake_help_is_the_native_snapshot() {
    for flag in ["--help", "-h"] {
        let (code, out, err) = relay(&["wake", flag]);
        assert_eq!(code, 0, "{flag} {out}{err}");
        assert_eq!(err, "", "{flag} {err}");
        assert!(
            out.contains("Manual wake (native, RUST-55)"),
            "{flag} {out}"
        );
        assert!(
            out.contains("uso: relay wake <inbox> <buzon>"),
            "{flag} {out}"
        );
        assert!(
            out.contains("RUST-91B"),
            "{flag} {out}"
        );
    }
}
