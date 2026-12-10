//! RUST-55 R3: snapshot of `relay wake --help` (ticket criterion 1).
//!
//! Every shape is native: the help is pinned, and a shape the binary does
//! not know is refused with the usage instead of reaching Python. No test
//! touches a live mailbox.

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
        assert!(!out.contains("Python"), "{flag} {out}");
    }
}

#[test]
fn unknown_wake_shapes_are_refused_natively() {
    for args in [
        &["wake", "--activos", "/no/repo"][..],
        &["wake", "--reap", "/no/repo"],
    ] {
        let (code, out, err) = relay(args);
        assert_eq!(code, 2, "{args:?} {out}{err}");
        assert!(
            err.contains("uso: relay wake <inbox> <buzon>"),
            "{args:?} {err}"
        );
    }
}
