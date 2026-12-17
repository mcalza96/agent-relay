//! EXE-REAL: `relay dev_worktree aprobar` invoked through a symlink in a
//! temp dir finds the skill root by walking from the canonical binary
//! (`exe_real`), not from the symlink path. The run then stops at the
//! identity check — proof it got past the root lookup — instead of dying
//! with the root-not-found error.

use std::process::Command;

#[cfg(unix)]
#[test]
fn symlinked_relay_finds_the_skill_root() {
    let dir = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(dir.path()).unwrap();
    // Installed-skill layout around a copy of the real binary.
    let skill = base.join("skill");
    let bin = skill.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(skill.join("SKILL.md"), "# skill\n").unwrap();
    let copia = bin.join("relay");
    std::fs::copy(env!("CARGO_BIN_EXE_relay"), &copia).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&copia, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // The PATH-style invocation: a symlink in an unrelated temp dir.
    let enlace_dir = base.join("enlace");
    std::fs::create_dir_all(&enlace_dir).unwrap();
    let enlace = enlace_dir.join("relay");
    std::os::unix::fs::symlink(&copia, &enlace).unwrap();
    // Inbox fixture: po and tecnica share the "claude" mailbox. Es buzón
    // válido (ROOT-INBOX-UNICO): con solo `.agent-relay/` el root ya no
    // llega a la comprobación de identidad.
    let root = base.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();

    let sha = "a".repeat(40);
    let salida = Command::new(&enlace)
        .args([
            "dev_worktree",
            "aprobar",
            &root.to_string_lossy(),
            "--pr",
            "7",
            "--sha",
            &sha,
        ])
        .current_dir(&enlace_dir)
        .env_remove("RELAY_REPO")
        .env("AGENT_RELAY_BUZON", "PM-x")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&salida.stderr);
    assert_eq!(salida.status.code(), Some(2), "{err}");
    assert!(!err.contains("no se encontró la raíz"), "{err}");
    assert!(
        err.contains("sin identidad válida en AGENT_RELAY_BUZON (claude)"),
        "{err}"
    );
}
