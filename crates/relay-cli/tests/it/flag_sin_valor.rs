//! FLAG-SIN-VALOR: a flag with a value that is present but has none
//! (`--candados-ok` as the last argument, or followed by another flag)
//! must fail closed: exit 2 with `<flag> requiere un valor` on stderr and
//! nothing signed or registered. Absent optional flags stay absent: they
//! reach the downstream checks instead of being rejected here.

use std::path::{Path, PathBuf};
use std::process::Command;

fn relay(root: &Path, args: &[&str]) -> (i32, String, String) {
    let full: Vec<String> = std::iter::once("dev_worktree")
        .chain(std::iter::once("aprobar"))
        .chain(std::iter::once(root.to_string_lossy().as_ref()))
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(&full)
        .env("AGENT_RELAY_BUZON", "PM-x")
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

/// Inbox fixture whose roles point at a mailbox the caller is not, so a
/// well-formed invocation stops at the identity check downstream — the
/// same shape as `raiz_symlink`.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("inbox");
    // Buzón válido (ROOT-INBOX-UNICO): con solo `.agent-relay/` el root ya
    // no llega a la validación de flags.
    std::fs::create_dir_all(root.join(".lanzar")).expect("buzon");
    std::fs::create_dir_all(root.join(".agent-relay")).expect("fixture dir");
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .expect("fixture config");
    dir
}

fn sha() -> String {
    "a".repeat(40)
}

#[test]
fn candados_ok_as_last_argument_fails_closed_without_signing() {
    let dir = fixture();
    let root = dir.path().join("inbox");
    let (code, out, err) = relay(&root, &["--pr", "7", "--sha", &sha(), "--candados-ok"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert!(err.contains("--candados-ok requiere un valor"), "{err}");
    assert!(
        !root.join(".sesiones/aprobaciones.jsonl").exists(),
        "no signature row may be written: {err}"
    );
}

#[test]
fn every_value_flag_without_a_value_is_rejected_before_signing() {
    let dir = fixture();
    let root = dir.path().join("inbox");
    let casos: Vec<(Vec<String>, &str)> = vec![
        (
            vec!["--sha".into(), sha(), "--pr".into()],
            "--pr requiere un valor",
        ),
        (
            vec!["--pr".into(), "7".into(), "--sha".into()],
            "--sha requiere un valor",
        ),
        (
            vec![
                "--pr".into(),
                "7".into(),
                "--sha".into(),
                sha(),
                "--nota".into(),
            ],
            "--nota requiere un valor",
        ),
        (
            vec![
                "--pr".into(),
                "7".into(),
                "--sha".into(),
                sha(),
                "--candados-ok".into(),
                "--sin-preview".into(),
            ],
            "--candados-ok requiere un valor",
        ),
        (
            vec![
                "--pr".into(),
                "7".into(),
                "--sha".into(),
                sha(),
                "--candados-ok".into(),
                "".into(),
            ],
            "--candados-ok requiere un valor",
        ),
    ];
    for (args, espera) in casos {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, out, err) = relay(&root, &refs);
        assert_eq!(code, 2, "{args:?} {out}{err}");
        assert_eq!(out, "", "{args:?} {out}{err}");
        assert!(err.contains(espera), "{args:?} {err}");
        assert!(
            !root.join(".sesiones/aprobaciones.jsonl").exists(),
            "no signature row may be written for {args:?}"
        );
    }
}

#[test]
fn absent_or_valued_optional_flags_are_not_rejected() {
    let dir = fixture();
    let root = dir.path().join("inbox");
    for args in [
        vec!["--pr", "7", "--sha", &sha()],
        vec!["--pr", "7", "--sha", &sha(), "--candados-ok", "M-123"],
        vec!["--pr", "7", "--sha", &sha(), "--nota", "hola"],
    ] {
        let (code, _out, err) = relay(&root, &args);
        assert_eq!(code, 2, "{args:?} {err}");
        assert!(
            !err.contains("requiere un valor"),
            "{args:?} must reach the downstream checks: {err}"
        );
    }
}
