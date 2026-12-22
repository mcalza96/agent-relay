//! No git the core spawns can open an editor: `GitCli` pins a
//! non-interactive session editor on every spawn, and a message-less
//! `git commit` under the session environment fails fast instead of
//! hanging on `vi`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::entorno::SESSION_NO_EDITOR;
use relay_git::arbol::{Git, GitCli};
use std::path::Path;
use std::process::Stdio;

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
}

fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    assert!(git(p, &["init", "-q", "-b", "main"]).status.success());
    assert!(git(p, &["config", "user.email", "t@t"]).status.success());
    assert!(git(p, &["config", "user.name", "t"]).status.success());
    tmp
}

#[test]
fn the_core_reports_a_non_interactive_editor() {
    let tmp = repo();
    // `git var` resolves the editor without spawning anything: even a
    // caller-provided interactive editor loses against the pin.
    assert_eq!(
        GitCli
            .correr_con_env(tmp.path(), &["var", "GIT_EDITOR"], &[("GIT_EDITOR", "vi")])
            .unwrap(),
        "true"
    );
    assert_eq!(
        GitCli.correr(tmp.path(), &["var", "GIT_EDITOR"]).unwrap(),
        "true"
    );
}

#[test]
fn commit_without_a_message_fails_fast_instead_of_opening_an_editor() {
    let tmp = repo();
    let p = tmp.path();
    std::fs::write(p.join("hecho.txt"), "x").unwrap();
    assert!(git(p, &["add", "hecho.txt"]).status.success());
    // The agent's shell session: pinned env, no terminal on stdin. git
    // must abort on the empty message, never wait on an editor.
    let inicio = std::time::Instant::now();
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(p)
        .arg("commit")
        .envs(SESSION_NO_EDITOR)
        // The assert reads git's English message, whatever the machine speaks.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        inicio.elapsed() < std::time::Duration::from_secs(20),
        "committing without -m must not wait on an editor"
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("empty commit message"),
        "aborts on the empty message instead of editing: {err}"
    );
}
