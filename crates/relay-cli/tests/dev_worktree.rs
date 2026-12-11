//! RUST-68 criterio 1: snapshot of `relay dev_worktree --help` and of the
//! routing of every live action, over scratch inbox fixtures.
//!
//! The per-action success paths live in their own files (`cerrar_cli`,
//! `descartar_cli`, `dev_worktree_cli`, `fusionar_cli`, `registrar_preview_cli`,
//! `reubicar_cli`, `retirar_ticket_cli`, ...); this file pins only the
//! contract: the help text, which side answers each action (native or the
//! Python bridge), and the usage errors. No `unwrap`/`expect`: failures are
//! asserted.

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

/// Byte-identical to `dev_worktree_help::help()`: the snapshot the ticket
/// asks for. A new action (or a rewording) must update both places at once.
const AYUDA: &str = "\
usage: relay dev_worktree <action> <root> [...]
live actions, one per line:
  aprobar <root> --pr N --sha SHA: approve the PR head of a delivery
  cerrar <root> (--pedido ID | --linea X) --integrado SHA: close a delivery or a line
  cerrar_tras_merge <root> --pedido ID --pr N --sha SHA: close after the merge lands
  descartar <root> --pedido ID --motivo M: discard a delivery
  entregar <root> --pedido ID --commit SHA [python]: deliver a commit for a request
  fusionar <root> --project P --pr N --head H: run the merge chain of one PR
  integrar <root> --pedido ID: integrate a delivery
  linea abrir <root> --linea L --pm P --repo R: open a line worktree
  linea descartar <root> --linea L --motivo M: discard a line
  linea podar-remotas <root>: prune remote line branches
  linea sincronizar <root> --linea L: sync a line
  mergear <root> (--pedido ID | --pr N): merge an approved PR
  registrar-pr <root> (--pedido ID | --linea L) --pr N --sha SHA: register a PR
  registrar-preview <root> (--pedido ID | --linea L): register a preview
  retener <root> --pedido ID --motivo M: hold a delivery
  retirar_ticket <root> --ticket T --motivo M: withdraw a ticket
  retirar_restos <root> --directorio DIR: withdraw leftover paths
  retocar <root> --pedido ID: retouch a delivery
  reubicar <root> --pedido ID [--continuar|--abortar]: rebase a delivery
  revisar <id> ok|devuelve [--root R]: record the reviewer verdict
  soltar <root> --pedido ID: release a held delivery
";

fn inbox() -> tempfile::TempDir {
    match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("tempdir: {e}"),
    }
}

#[test]
fn help_without_action_is_the_snapshot() {
    let (code, out, err) = relay(&["dev_worktree"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert_eq!(err, AYUDA, "{err}");
}

#[test]
fn explicit_help_flag_answers_the_same_snapshot() {
    let (code, out, err) = relay(&["dev_worktree", "--help"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert_eq!(err, AYUDA, "{err}");
}

#[test]
fn unknown_action_names_itself_before_the_snapshot() {
    let (code, out, err) = relay(&["dev_worktree", "noexiste"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert!(
        err.contains("unknown dev_worktree action 'noexiste'"),
        "{err}"
    );
    assert!(err.ends_with(AYUDA), "{err}");
}

#[test]
fn native_usage_errors_come_from_the_binary() {
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    for (args, espera) in [
        (
            vec!["dev_worktree", "retener", &root],
            "retener requiere --pedido",
        ),
        (
            vec!["dev_worktree", "soltar", &root],
            "soltar requiere --pedido",
        ),
        (
            vec!["dev_worktree", "integrar"],
            "uso: relay dev_worktree integrar",
        ),
        (
            vec!["dev_worktree", "revisar"],
            "uso: relay dev_worktree revisar",
        ),
        (
            vec!["dev_worktree", "aprobar"],
            "uso: relay dev_worktree aprobar",
        ),
        (
            vec!["dev_worktree", "linea", "abrir", &root],
            "linea abrir requiere --pm y --repo",
        ),
        (
            vec!["dev_worktree", "linea", "sincronizar", &root],
            "linea sincronizar requiere --linea",
        ),
    ] {
        let (code, _, err) = relay(&args);
        assert_eq!(code, 2, "{args:?} {err}");
        assert!(err.contains(espera), "{args:?} {err}");
        assert!(!err.contains("Traceback"), "{args:?} {err}");
    }
}

#[test]
fn malformed_cerrar_answers_native_error() {
    // RUST-94: no Python router left; a known-but-not-native action answers
    // the native tail error, never delegates.
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "cerrar", &root]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("unrecognized subcommand 'dev_worktree cerrar'"),
        "{err}"
    );
    assert!(
        !err.contains("Traceback") && !err.contains("relay.py"),
        "{err}"
    );
}

#[test]
fn entregar_help_answers_native_error() {
    // RUST-94: `entregar` is not native yet (future ticket); `--help` answers
    // the native tail error, not the Python argparse text.
    let (code, _, err) = relay(&["dev_worktree", "entregar", "--help"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("unrecognized subcommand 'dev_worktree entregar'"),
        "{err}"
    );
    assert!(
        !err.contains("Traceback") && !err.contains("relay.py"),
        "{err}"
    );
}

#[test]
fn entregar_without_commit_answers_native_error() {
    // RUST-94: same native tail error without `--commit`, no Python argparse.
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "entregar", &root, "--pedido", "P"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("unrecognized subcommand 'dev_worktree entregar'"),
        "{err}"
    );
    assert!(
        !err.contains("Traceback") && !err.contains("relay.py"),
        "{err}"
    );
}
