//! MAQUINA-CONTRATO-B: `relay maquina` writes `docs/MAQUINA.md` from the
//! table, checks it byte-identical, and prints the dev-prompt section.
//! End to end through the built binary over throwaway checkouts.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn checkout() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-maquina-cli-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(binary());
    cmd.arg("maquina").arg("--repo").arg(dir);
    cmd.args(args);
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn write_is_byte_identical_to_stdout_and_passes_check() {
    let dir = checkout();
    let (rc, _, _) = run(&dir, &[]);
    assert_eq!(rc, 0, "write exits zero");
    let written = std::fs::read_to_string(dir.join("docs").join("MAQUINA.md")).unwrap();
    let (rc, stdout, _) = run(&dir, &["--stdout"]);
    assert_eq!(rc, 0, "stdout exits zero");
    assert_eq!(stdout, written, "file matches stdout byte for byte");
    let (rc, out, _) = run(&dir, &["--check"]);
    assert_eq!(rc, 0, "check exits zero on a fresh write: {out}");
    assert!(out.contains("matches the table"), "check says so: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_fails_on_a_hand_edited_file() {
    let dir = checkout();
    let (rc, _, _) = run(&dir, &[]);
    assert_eq!(rc, 0, "write exits zero");
    std::fs::write(dir.join("docs").join("MAQUINA.md"), "# edited by hand\n").unwrap();
    let (rc, _, err) = run(&dir, &["--check"]);
    assert_eq!(rc, 1, "check rejects a hand edit");
    assert!(err.contains("differs"), "check says why: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prompt_prints_the_writer_rule() {
    let dir = checkout();
    let (rc, out, _) = run(&dir, &["--prompt"]);
    assert_eq!(rc, 0, "prompt exits zero");
    assert!(out.contains("relay-log"), "names the single writer: {out}");
    assert!(out.contains("eventos.db"), "names the event store: {out}");
    assert!(
        out.contains("crates/relay-core/src/maquina.rs"),
        "points at the table: {out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
