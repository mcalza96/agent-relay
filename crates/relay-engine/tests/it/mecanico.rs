//! PM-MECHANICAL-BY-CODE: retry continues the previous attempt, the launcher
//! refuses a mechanical relaunch naming the PM command, and `retocar` runs
//! the `[retoque]` commands, commits with the trailer and delivers again.
//!
//! One test per goal, over the decision core (no clock, no network; goal 3
//! uses a scripted git tree).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::retoque;
use relay_git::arbol::GitCli;
use serde_json::json;
use std::process::Command;



use relay_core::testkit::git::run as git;

// Goal 3: `retocar` runs `[retoque] comandos`, commits with the trailer and
// delivers the new head again; without the section it refuses naming it.
#[test]
fn retocar_corre_fija_y_entrega_de_nuevo() {
    let d = tempfile::tempdir().unwrap();
    let project = relay_core::fs::canonical(d.path()).unwrap().join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    let id = "T-9--PM-x--1";
    let (dir, branch) = relay_engine::lanzamiento::ubicacion(&project, id);
    std::fs::create_dir_all(&dir).unwrap();
    // Both the project (the launch must come from the main checkout) and the
    // request worktree are git checkouts; the fix-up commits in the latter.
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.email", "t@t"]);
    git(&dir, &["config", "user.name", "t"]);
    std::fs::write(dir.join("a.txt"), "uno\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[retoque]\ncomandos = [\"printf 'retoque\\\\n' >> a.txt\"]\nfases = [\"fase-x\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": id, "project": project, "branch": branch,
                   "base": base, "directory": dir})
        ),
    )
    .unwrap();
    let salida = retoque::aplicar(&root, id, &GitCli).expect("el retoque aplica");
    assert_eq!(salida.get("id").and_then(|v| v.as_str()), Some(id));
    assert_eq!(
        salida.get("committed").and_then(|v| v.as_bool()),
        Some(true)
    );
    let head = salida
        .get("commit")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!head.is_empty() && head != base);
    let mensaje = git(&dir, &["log", "-1", "--format=%B"]);
    assert!(
        mensaje.contains(&retoque::trailer(id)),
        "el commit lleva el trailer: {mensaje}"
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    // Without `[retoque]` the refusal names the section.
    std::fs::write(project.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    let err = retoque::aplicar(&root, id, &GitCli).unwrap_err();
    assert!(err.contains("[retoque]"), "{err}");
    // The redelivery goes through the request's own command with the new head.
    let chivato = d.path().join("relay-falso.sh");
    let registro = d.path().join("argv.txt");
    std::fs::write(
        &chivato,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\npwd >> {}\n",
            registro.display(),
            registro.display()
        ),
    )
    .unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(&chivato)
        .output()
        .unwrap();
    let rc = retoque::entregar_con(&chivato, &root, id, &head, &dir);
    assert_eq!(rc, 0);
    let lineas: Vec<String> = std::fs::read_to_string(&registro)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        lineas,
        vec![
            "dev_worktree".to_string(),
            "entregar".to_string(),
            root.display().to_string(),
            "--pedido".to_string(),
            id.to_string(),
            "--commit".to_string(),
            head,
            dir.display().to_string(),
        ]
    );
}
