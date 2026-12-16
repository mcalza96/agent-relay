//! ESCANEO-ACOTADO: `relay scan decidir` blocks a recursive walk rooted
//! outside the worktree (naming the bounded root), lets narrow roots pass,
//! and fails open on bad usage. On main the subcommand does not exist, so
//! these fail on the exit/stdout assertions, not on an import error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn proyecto() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wt = dir.path().join("wt");
    std::fs::create_dir_all(&wt).expect("worktree dir");
    (dir, wt)
}

fn decidir(wt: &Path, home: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .arg("scan")
        .arg("decidir")
        .args(args)
        .arg("--worktree")
        .arg(wt)
        .arg("--home")
        .arg(home)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[test]
fn walk_outside_the_worktree_is_blocked_with_the_bounded_root() {
    let (_dir, wt) = proyecto();
    let home = PathBuf::from("/home/dev");
    let (code, out) = decidir(
        &wt,
        &home,
        &["--comando", "find / -name *.crate -path *go*"],
    );
    assert_eq!(code, 0, "fail-open exit even when blocked");
    assert!(
        out.starts_with("bloqueado: unbounded-scan") && out.contains("~/.cargo/registry"),
        "{out}"
    );
}

#[test]
fn home_roots_block_and_npm_searches_name_node_modules() {
    let (_dir, wt) = proyecto();
    let home = PathBuf::from("/home/dev");
    for comando in ["find ~ -name x", "grep -r x /", "du -sh ~", "rg x $HOME"] {
        let (code, out) = decidir(&wt, &home, &["--comando", comando]);
        assert_eq!(code, 0);
        assert!(
            out.starts_with("bloqueado: unbounded-scan"),
            "{comando}: {out}"
        );
    }
    let (code, out) = decidir(&wt, &home, &["--comando", "find / -name package.json"]);
    assert_eq!(code, 0);
    assert!(out.contains("node_modules"), "{out}");
}

#[test]
fn narrow_roots_pass_silently() {
    let (_dir, wt) = proyecto();
    let home = PathBuf::from("/home/dev");
    let dentro = wt.join("src").to_string_lossy().into_owned();
    for comando in [
        "find . -name x".to_string(),
        "find crates -name x".to_string(),
        "grep -r x src".to_string(),
        format!("find {dentro} -name x"),
        format!("find {}/.cargo/registry -name x", home.to_string_lossy()),
    ] {
        let (code, out) = decidir(&wt, &home, &["--comando", &comando]);
        assert_eq!(
            (code, out.as_str()),
            (0, ""),
            "an allow prints nothing: {comando}"
        );
    }
}

#[test]
fn missing_command_and_bad_usage_fail_open() {
    let (_dir, wt) = proyecto();
    let home = PathBuf::from("/home/dev");
    let (code, out) = decidir(&wt, &home, &[]);
    assert_eq!((code, out.as_str()), (0, ""));
    let (code, out) = decidir(&wt, &home, &["--comando", ""]);
    assert_eq!((code, out.as_str()), (0, ""));
}
