//! `checks_registro::exigir`: the tree checks of registrar-pr (frontera and
//! freno as checks, owner 2026-12-07).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::checks_registro::{exigir, Contexto};
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

/// Serializes the process-wide `HOME` swap below: tests of one binary run
/// in parallel threads sharing one environment.
static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Isolated `HOME` with a single slot, installed as the process `HOME` for
/// the test: no test may take the real machine slot. Restores the previous
/// `HOME` on drop; holds the shared lock so parallel tests of this binary
/// do not race on the process environment.
struct IsolatedHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    _home: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
}

fn isolated_home_with_one_slot() -> IsolatedHome {
    let lock = HOME_LOCK.lock().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[resources]\nheavy_slots = 1\n",
    )
    .unwrap();
    let previous = std::env::var_os("HOME");
    // The static lock above serializes every process-env mutation
    // of `HOME` in this test binary.
    std::env::set_var("HOME", home.path());
    IsolatedHome {
        _lock: lock,
        _home: home,
        previous,
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        // The guard still holds the lock (field drop order runs
        // this before the fields).
        match self.previous.take() {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn proyecto(checks: &str) -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        format!("checks_registro = [{checks}]\n"),
    )
    .unwrap();
    std::fs::write(p.join("marca.txt"), "del head\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "head"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (d, head)
}

fn contexto<'a>(head: &'a str, inbox: &'a Path) -> Contexto<'a> {
    Contexto {
        base: "base-sha",
        head,
        inbox,
        candados_ok: Some("OK del dueño M-1: x"),
        estado_ok: None,
    }
}

#[test]
fn sin_checks_declarados_registra() {
    let d = tempfile::tempdir().unwrap();
    let c = contexto("abc", d.path());
    assert_eq!(exigir(d.path(), &GitCli, &c), Ok(()));
}

#[test]
fn los_checks_ven_el_arbol_del_head_y_el_contexto() {
    let _isolated_home = isolated_home_with_one_slot();
    let (d, head) = proyecto(
        r#"'grep -q "del head" marca.txt', 'test "$GATE_HEAD" = "$(git rev-parse HEAD)" && test "$GATE_BASE" = base-sha', 'test "$RELAY_CANDADOS_OK" = "OK del dueño M-1: x" && test -z "$RELAY_ESTADO_OK"'"#,
    );
    let inbox = tempfile::tempdir().unwrap();
    assert_eq!(
        exigir(d.path(), &GitCli, &contexto(&head, inbox.path())),
        Ok(())
    );
}

#[test]
fn un_check_rojo_no_registra_y_cita_su_salida() {
    let _isolated_home = isolated_home_with_one_slot();
    let (d, head) =
        proyecto(r#"'true', 'echo "frontera: violación sin deuda X"; exit 1', 'echo nunca'"#);
    let inbox = tempfile::tempdir().unwrap();
    let e = exigir(d.path(), &GitCli, &contexto(&head, inbox.path())).unwrap_err();
    assert!(
        e.starts_with("check `echo \"frontera: violación sin` en rojo:"),
        "{e}"
    );
    assert!(e.contains("frontera: violación sin deuda X"), "{e}");
    assert!(!e.contains("nunca"), "phases stop at the first red: {e}");
}

#[test]
fn un_head_que_porta_su_check_se_juzga_con_su_propia_lista() {
    let _isolated_home = isolated_home_with_one_slot();
    // main's list calls a module the head deletes; the head ports the check.
    let (d, _) = proyecto("'test -f viejo.py'");
    let p = d.path();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "checks_registro = ['test ! -f viejo.py']\n",
    )
    .unwrap();
    git(p, &["commit", "-qam", "porta el check"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    // The checkout that registers still holds main's list.
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "checks_registro = ['test -f viejo.py']\n",
    )
    .unwrap();
    let c = contexto(&head, p);
    assert_eq!(exigir(p, &GitCli, &c), Ok(()));
}
